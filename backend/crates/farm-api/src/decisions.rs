//! `POST /v1/decisions/{decision_id}/feedback` (FR-10, tech spec §6.2): the farmer accepts,
//! rejects or snoozes advice from their feed.
//!
//! The answer is stored with the decision for model training (Q12) and shown in the feed. When it
//! answers the field's latest decision, rejecting or snoozing holds that kind of advice back for a
//! while, so the loop does not give it again right away; accepting lifts such a hold.

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Duration, Utc};
use farm_common::{
    db::{Feedback, HoldChange},
    model::{FieldState, Hold},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    AppState,
    auth::{AuthUser, Role},
    error::ApiError,
};

/// How long rejected advice is held back. It then comes back only if the advice changes.
pub const REJECT_HOLD: Duration = Duration::hours(12);
/// How long snoozed advice is held back. It is then given again if the model still proposes it.
pub const SNOOZE_HOLD: Duration = Duration::hours(2);
/// Longest note kept with an answer, in characters.
const NOTE_MAX: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Accept,
    Reject,
    Snooze,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Reject => "reject",
            Self::Snooze => "snooze",
        }
    }

    /// The feed item's status after this answer.
    fn status(self) -> &'static str {
        match self {
            Self::Accept => "accepted",
            Self::Reject => "rejected",
            Self::Snooze => "snoozed",
        }
    }
}

#[derive(Deserialize)]
pub struct FeedbackBody {
    action: Action,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Serialize)]
struct FeedbackAnswer {
    decision_id: Uuid,
    status: &'static str,
    /// Until when this kind of advice is held back for the field, if the answer set a hold.
    hold_until: Option<DateTime<Utc>>,
}

/// The note, trimmed; `None` when blank.
fn clean_note(note: Option<&str>) -> Result<Option<&str>, ApiError> {
    let Some(note) = note.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if note.chars().count() > NOTE_MAX {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_feedback",
            format!("note is longer than {NOTE_MAX} characters"),
        ));
    }
    Ok(Some(note))
}

/// What answering decision `decision_id` of kind `kind` does to the field's hold. Only an answer
/// to the field's latest decision changes it: an older one is about advice already replaced.
pub fn hold_change(
    state: Option<&FieldState>,
    decision_id: Uuid,
    kind: &str,
    action: Action,
    now: DateTime<Utc>,
) -> HoldChange {
    let Some(state) = state.filter(|s| s.last_decision_id == Some(decision_id)) else {
        return HoldChange::Keep;
    };
    let hold = |d: Duration, repeat| {
        HoldChange::Set(Hold {
            kind: kind.to_owned(),
            until: now + d,
            repeat,
        })
    };
    match action {
        Action::Reject => hold(REJECT_HOLD, false),
        Action::Snooze => hold(SNOOZE_HOLD, true),
        Action::Accept if state.hold.as_ref().is_some_and(|h| h.kind == kind) => HoldChange::Clear,
        Action::Accept => HoldChange::Keep,
    }
}

/// 404 for a decision that is not in the caller's feed, so other farmers' ids cannot be probed.
/// Answering again replaces the earlier answer; the same answer again changes nothing.
pub async fn feedback(
    State(app): State<AppState>,
    user: AuthUser,
    Path(decision_id): Path<Uuid>,
    body: Result<Json<FeedbackBody>, JsonRejection>,
) -> Result<Response, ApiError> {
    user.require(&[Role::Farmer, Role::Manager])?;
    let Json(req) = body?;
    let note = clean_note(req.note.as_deref())?;
    let decision = app
        .store
        .answerable_decision(user.user_id, decision_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let now = Utc::now();
    let state = app.store.field_state(decision.field_id).await?;
    let hold = hold_change(state.as_ref(), decision_id, &decision.kind, req.action, now);
    let feedback = Feedback {
        action: req.action.as_str(),
        status: req.action.status(),
        note,
        by: user.user_id,
        at: now,
    };
    app.store
        .record_feedback(&decision, &feedback, &hold)
        .await?;
    metrics::counter!("feedback_total", "action" => req.action.as_str()).increment(1);
    tracing::info!(%decision_id, field_id = %decision.field_id, action = req.action.as_str(), "feedback recorded");
    Ok(Json(FeedbackAnswer {
        decision_id,
        status: req.action.status(),
        hold_until: match hold {
            HoldChange::Set(h) => Some(h.until),
            _ => None,
        },
    })
    .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(last: Uuid, hold: Option<&str>) -> FieldState {
        FieldState {
            field_id: Uuid::nil(),
            farm_id: None,
            farmer_id: None,
            crop: "rice".into(),
            stage: "tillering".into(),
            grid_cell: String::new(),
            soil_moisture: None,
            last_reading_at: None,
            last_decision: Some("irrigate".into()),
            last_decision_id: Some(last),
            hold: hold.map(|kind| Hold {
                kind: kind.into(),
                until: Utc::now(),
                repeat: true,
            }),
            automation_enabled: false,
            auto_threshold: 0.85,
            max_litres_day: 0.0,
            thresholds: Default::default(),
        }
    }

    #[test]
    fn only_an_answer_to_the_latest_decision_changes_the_hold() {
        let (latest, older, now) = (Uuid::new_v4(), Uuid::new_v4(), Utc::now());
        let s = state(latest, None);
        let change = |id, action| hold_change(Some(&s), id, "irrigate", action, now);
        assert_eq!(
            change(latest, Action::Reject),
            HoldChange::Set(Hold {
                kind: "irrigate".into(),
                until: now + REJECT_HOLD,
                repeat: false
            })
        );
        assert_eq!(
            change(latest, Action::Snooze),
            HoldChange::Set(Hold {
                kind: "irrigate".into(),
                until: now + SNOOZE_HOLD,
                repeat: true
            })
        );
        assert_eq!(change(latest, Action::Accept), HoldChange::Keep);
        for action in [Action::Accept, Action::Reject, Action::Snooze] {
            assert_eq!(change(older, action), HoldChange::Keep, "{action:?}");
        }
        assert_eq!(
            hold_change(None, latest, "irrigate", Action::Reject, now),
            HoldChange::Keep
        );
    }

    #[test]
    fn accepting_lifts_a_hold_on_that_advice() {
        let (latest, now) = (Uuid::new_v4(), Utc::now());
        let snoozed = state(latest, Some("irrigate"));
        assert_eq!(
            hold_change(Some(&snoozed), latest, "irrigate", Action::Accept, now),
            HoldChange::Clear
        );
        let other = state(latest, Some("wait"));
        assert_eq!(
            hold_change(Some(&other), latest, "irrigate", Action::Accept, now),
            HoldChange::Keep
        );
    }

    #[test]
    fn notes_are_trimmed_and_capped() {
        assert_eq!(clean_note(None).ok(), Some(None));
        assert_eq!(clean_note(Some("   ")).ok(), Some(None));
        assert_eq!(clean_note(Some(" rained ")).ok(), Some(Some("rained")));
        let long = "ក".repeat(NOTE_MAX);
        assert!(
            clean_note(Some(&long)).is_ok(),
            "counts characters, not bytes"
        );
        assert!(clean_note(Some(&format!("{long}x"))).is_err());
    }
}
