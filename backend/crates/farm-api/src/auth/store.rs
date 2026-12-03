//! Sign-in tables (`schema/V002__auth.cql`) and the user lookups the API needs.
//!
//! `otp_codes` is written only with lightweight transactions and read with `LOCAL_SERIAL`, so
//! two requests for the same phone cannot both use one attempt, or both take one code. These are
//! low-traffic routes, where tech spec §4.3 allows LWTs.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use farm_common::db::{lwt_applied, prepare};
use scylla::{
    client::session::Session,
    statement::{Consistency, SerialConsistency, prepared::PreparedStatement},
};
use uuid::Uuid;

use super::Role;

#[derive(Clone)]
pub struct AuthStore {
    session: Arc<Session>,
    q: Arc<Statements>,
}

struct Statements {
    get_otp: PreparedStatement,
    insert_otp: PreparedStatement,
    replace_otp: PreparedStatement,
    count_attempt: PreparedStatement,
    take_otp: PreparedStatement,
    get_user_id: PreparedStatement,
    claim_phone: PreparedStatement,
    get_user: PreparedStatement,
    insert_user: PreparedStatement,
    insert_refresh: PreparedStatement,
    get_refresh: PreparedStatement,
    take_refresh: PreparedStatement,
    is_advised: PreparedStatement,
}

/// The current code for a phone.
#[derive(Debug, Clone)]
pub struct StoredCode {
    pub code_hash: Option<String>,
    pub attempts: Option<i32>,
    pub sent_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct User {
    pub user_id: Uuid,
    pub phone: String,
    pub name: String,
    pub role: Role,
    pub lang: String,
}

impl AuthStore {
    pub async fn prepare(session: Arc<Session>, timeout: Duration) -> Result<Self> {
        let s = &session;
        let t = timeout;
        use Consistency::{LocalOne, LocalQuorum, LocalSerial};
        let q = Statements {
            get_otp: prepare(
                s,
                t,
                LocalSerial,
                true,
                "SELECT code_hash, attempts, sent_at FROM otp_codes WHERE phone = ?",
            )
            .await?,
            insert_otp: lwt(prepare(
                s,
                t,
                LocalQuorum,
                false,
                "INSERT INTO otp_codes (phone, code_hash, attempts, sent_at) VALUES (?, ?, 0, ?) \
                 IF NOT EXISTS USING TTL ?",
            )
            .await?),
            replace_otp: lwt(prepare(
                s,
                t,
                LocalQuorum,
                false,
                "UPDATE otp_codes USING TTL ? SET code_hash = ?, attempts = 0, sent_at = ? \
                 WHERE phone = ? IF sent_at = ?",
            )
            .await?),
            count_attempt: lwt(prepare(
                s,
                t,
                LocalQuorum,
                false,
                "UPDATE otp_codes USING TTL ? SET attempts = ? WHERE phone = ? IF attempts = ?",
            )
            .await?),
            take_otp: lwt(prepare(
                s,
                t,
                LocalQuorum,
                false,
                "DELETE FROM otp_codes WHERE phone = ? IF code_hash = ?",
            )
            .await?),
            get_user_id: prepare(
                s,
                t,
                LocalQuorum,
                true,
                "SELECT user_id FROM users_by_phone WHERE phone = ?",
            )
            .await?,
            claim_phone: lwt(prepare(
                s,
                t,
                LocalQuorum,
                false,
                "INSERT INTO users_by_phone (phone, user_id) VALUES (?, ?) IF NOT EXISTS",
            )
            .await?),
            get_user: prepare(
                s,
                t,
                LocalQuorum,
                true,
                "SELECT phone, name, role, lang FROM users WHERE user_id = ?",
            )
            .await?,
            insert_user: prepare(
                s,
                t,
                LocalQuorum,
                true,
                "INSERT INTO users (user_id, phone, name, role, lang, created_at) \
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .await?,
            insert_refresh: prepare(
                s,
                t,
                LocalQuorum,
                true,
                "INSERT INTO refresh_tokens (token_hash, user_id, issued_at, expires_at) \
                 VALUES (?, ?, ?, ?) USING TTL ?",
            )
            .await?,
            get_refresh: prepare(
                s,
                t,
                LocalQuorum,
                true,
                "SELECT user_id, expires_at FROM refresh_tokens WHERE token_hash = ?",
            )
            .await?,
            take_refresh: lwt(prepare(
                s,
                t,
                LocalQuorum,
                false,
                "DELETE FROM refresh_tokens WHERE token_hash = ? IF EXISTS",
            )
            .await?),
            is_advised: prepare(
                s,
                t,
                LocalOne,
                true,
                "SELECT farm_id FROM advised_farms WHERE agronomist_id = ? AND farm_id = ?",
            )
            .await?,
        };
        Ok(Self {
            session,
            q: Arc::new(q),
        })
    }

    pub async fn code(&self, phone: &str) -> Result<Option<StoredCode>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_otp, (phone,))
            .await?
            .into_rows_result()?;
        Ok(rows
            .maybe_first_row::<(Option<String>, Option<i32>, Option<DateTime<Utc>>)>()?
            .map(|(code_hash, attempts, sent_at)| StoredCode {
                code_hash,
                attempts,
                sent_at,
            }))
    }

    /// Stores a new code with no attempts. `previous` is the row read before (`None` if there was
    /// none); `false` when another request changed it in between.
    pub async fn put_code(
        &self,
        phone: &str,
        code_hash: &str,
        now: DateTime<Utc>,
        ttl_secs: i32,
        previous: Option<&StoredCode>,
    ) -> Result<bool> {
        let result = match previous {
            None => {
                self.session
                    .execute_unpaged(&self.q.insert_otp, (phone, code_hash, now, ttl_secs))
                    .await?
            }
            Some(p) => {
                self.session
                    .execute_unpaged(
                        &self.q.replace_otp,
                        (ttl_secs, code_hash, now, phone, p.sent_at),
                    )
                    .await?
            }
        };
        lwt_applied(result)
    }

    /// Records one more guess, if nobody else did since `seen` was read.
    pub async fn count_attempt(
        &self,
        phone: &str,
        seen: Option<i32>,
        ttl_secs: i32,
    ) -> Result<bool> {
        let next = seen.unwrap_or(0) + 1;
        let result = self
            .session
            .execute_unpaged(&self.q.count_attempt, (ttl_secs, next, phone, seen))
            .await?;
        lwt_applied(result)
    }

    /// Deletes the code, if it is still `code_hash`: a code signs in once.
    pub async fn take_code(&self, phone: &str, code_hash: &str) -> Result<bool> {
        let result = self
            .session
            .execute_unpaged(&self.q.take_otp, (phone, code_hash))
            .await?;
        lwt_applied(result)
    }

    pub async fn user(&self, user_id: Uuid) -> Result<Option<User>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_user, (user_id,))
            .await?
            .into_rows_result()?;
        let Some((phone, name, role, lang)) = rows.maybe_first_row::<(
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        )>()?
        else {
            return Ok(None);
        };
        let role = role.as_deref().unwrap_or("farmer");
        Ok(Some(User {
            user_id,
            phone: phone.unwrap_or_default(),
            name: name.unwrap_or_default(),
            role: role
                .parse()
                .with_context(|| format!("user {user_id} has an unknown role"))?,
            lang: lang.unwrap_or_default(),
        }))
    }

    async fn user_id_by_phone(&self, phone: &str) -> Result<Option<Uuid>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_user_id, (phone,))
            .await?
            .into_rows_result()?;
        Ok(rows
            .maybe_first_row::<(Option<Uuid>,)>()?
            .and_then(|(id,)| id))
    }

    /// The account for `phone`, created as a farmer on first sign-in. Safe when two first
    /// sign-ins race: `users_by_phone` is claimed with `IF NOT EXISTS`, and the loser uses the
    /// winner's id.
    pub async fn user_for_phone(
        &self,
        phone: &str,
        name: &str,
        lang: &str,
        now: DateTime<Utc>,
    ) -> Result<User> {
        let user_id = match self.user_id_by_phone(phone).await? {
            Some(id) => id,
            None => {
                let id = Uuid::new_v4();
                let claimed = lwt_applied(
                    self.session
                        .execute_unpaged(&self.q.claim_phone, (phone, id))
                        .await?,
                )?;
                if claimed {
                    id
                } else {
                    self.user_id_by_phone(phone)
                        .await?
                        .context("users_by_phone: lost the race but found no row")?
                }
            }
        };
        if let Some(user) = self.user(user_id).await? {
            return Ok(user);
        }
        // New account, or a first sign-in that stopped between the two writes.
        let user = User {
            user_id,
            phone: phone.to_owned(),
            name: name.to_owned(),
            role: Role::Farmer,
            lang: lang.to_owned(),
        };
        self.session
            .execute_unpaged(
                &self.q.insert_user,
                (user_id, phone, name, user.role.as_str(), lang, now),
            )
            .await?;
        tracing::info!(%user_id, "account created");
        Ok(user)
    }

    pub async fn put_refresh(
        &self,
        token_hash: &str,
        user_id: Uuid,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<()> {
        let ttl = i32::try_from((expires_at - now).num_seconds()).unwrap_or(i32::MAX);
        self.session
            .execute_unpaged(
                &self.q.insert_refresh,
                (token_hash, user_id, now, expires_at, ttl),
            )
            .await?;
        Ok(())
    }

    /// Consumes a refresh token: its user, unless it is unknown, expired or already used.
    pub async fn take_refresh(&self, token_hash: &str, now: DateTime<Utc>) -> Result<Option<Uuid>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_refresh, (token_hash,))
            .await?
            .into_rows_result()?;
        let Some((Some(user_id), expires_at)) =
            rows.maybe_first_row::<(Option<Uuid>, Option<DateTime<Utc>>)>()?
        else {
            return Ok(None);
        };
        if expires_at.is_none_or(|e| e <= now) {
            return Ok(None);
        }
        let taken = lwt_applied(
            self.session
                .execute_unpaged(&self.q.take_refresh, (token_hash,))
                .await?,
        )?;
        Ok(taken.then_some(user_id))
    }

    /// Whether `agronomist_id` advises `farm_id`.
    pub async fn advises(&self, agronomist_id: Uuid, farm_id: Uuid) -> Result<bool> {
        let rows = self
            .session
            .execute_unpaged(&self.q.is_advised, (agronomist_id, farm_id))
            .await?
            .into_rows_result()?;
        Ok(rows.rows_num() > 0)
    }
}

/// Conditional statements: serial phase in the local datacenter. Not retried automatically: a
/// timed-out LWT may have been applied.
fn lwt(mut ps: PreparedStatement) -> PreparedStatement {
    ps.set_serial_consistency(Some(SerialConsistency::LocalSerial));
    ps
}
