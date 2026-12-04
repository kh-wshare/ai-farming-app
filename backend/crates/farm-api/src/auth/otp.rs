//! Sign-in codes: phone numbers, code generation, hashing and delivery.

use anyhow::Result;
use chrono::Duration;
use farm_common::OtpDelivery;
use farm_notify::{SmsOutcome, SmsSender};
use hmac::{Hmac, Mac};
use rand::Rng;
use sha2::Sha256;

use super::token::{hex, unhex};

/// How long a code stays valid.
pub const CODE_TTL: Duration = Duration::minutes(5);
/// How long before the same phone may ask for another code.
pub const RESEND_AFTER: Duration = Duration::seconds(60);
/// Wrong guesses allowed per code; after that a new code is needed.
pub const MAX_ATTEMPTS: i32 = 5;

/// `raw` in E.164 (`+` and 8–15 digits, no leading 0), ignoring spaces, dashes, dots and
/// brackets. `None` when it is not a phone number.
pub fn normalize_phone(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(16);
    for (i, c) in raw.trim().chars().enumerate() {
        match c {
            '+' if i == 0 => out.push('+'),
            '0'..='9' => out.push(c),
            ' ' | '-' | '.' | '(' | ')' => {}
            _ => return None,
        }
    }
    let digits = out.strip_prefix('+')?;
    let ok = (8..=15).contains(&digits.len()) && !digits.starts_with('0');
    ok.then_some(out)
}

/// A new 6-digit code.
pub fn new_code() -> String {
    format!("{:06}", rand::rng().random_range(0..1_000_000u32))
}

/// Codes are stored as HMAC-SHA256(key, phone ":" code). A plain hash of a 6-digit code would be
/// reversed in a moment by anyone who reads the table; the key stays in the API.
pub struct CodeHasher {
    key: Vec<u8>,
}

impl CodeHasher {
    /// Derives the key from the JWT secret, so neither key can stand in for the other.
    pub fn new(secret: &[u8]) -> Self {
        let mut mac = Self::mac(secret);
        mac.update(b"farm-api sign-in code v1");
        Self {
            key: mac.finalize().into_bytes().to_vec(),
        }
    }

    fn mac(key: &[u8]) -> Hmac<Sha256> {
        <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC accepts keys of any length")
    }

    fn keyed(&self, phone: &str, code: &str) -> Hmac<Sha256> {
        let mut mac = Self::mac(&self.key);
        mac.update(phone.as_bytes());
        mac.update(b":");
        mac.update(code.as_bytes());
        mac
    }

    pub fn hash(&self, phone: &str, code: &str) -> String {
        hex(&self.keyed(phone, code).finalize().into_bytes())
    }

    /// Constant-time check of `code` against a stored [`CodeHasher::hash`].
    pub fn verify(&self, phone: &str, code: &str, stored: &str) -> bool {
        unhex(stored).is_some_and(|tag| self.keyed(phone, code).verify_slice(&tag).is_ok())
    }
}

/// Sends `code` to `phone`. `false` when the SMS gateway will not send to this number. The route
/// checks for [`OtpDelivery::Disabled`] before making a code.
pub async fn deliver(
    delivery: OtpDelivery,
    sms: &dyn SmsSender,
    phone: &str,
    code: &str,
) -> Result<bool> {
    match delivery {
        OtpDelivery::Log => {
            tracing::warn!(
                phone,
                code,
                "sign-in code (OTP_DELIVERY=log: no SMS is sent)"
            );
            Ok(true)
        }
        OtpDelivery::Sms => {
            let text = format!(
                "Your sign-in code is {code}. It expires in {} minutes. Do not share it.",
                CODE_TTL.num_minutes()
            );
            match sms.send(phone, &text).await? {
                SmsOutcome::Sent => Ok(true),
                SmsOutcome::Refused(why) => {
                    tracing::info!(phone, why, "SMS gateway refused the sign-in code");
                    Ok(false)
                }
            }
        }
        OtpDelivery::Disabled => anyhow::bail!("sign-in code delivery is disabled"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phones_are_normalized_to_e164() {
        assert_eq!(
            normalize_phone(" +855 12-345 678 ").as_deref(),
            Some("+85512345678")
        );
        assert_eq!(
            normalize_phone("+1 (555) 555.0100").as_deref(),
            Some("+15555550100")
        );
        for bad in [
            "",
            "85512345678",
            "+0855123456",
            "+1234567",
            "+1234567890123456",
            "+855+12345678",
            "+85512345678x",
            "+８５５12345678",
        ] {
            assert_eq!(normalize_phone(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn codes_are_six_digits() {
        for _ in 0..200 {
            let c = new_code();
            assert_eq!(c.len(), 6, "{c}");
            assert!(c.chars().all(|d| d.is_ascii_digit()), "{c}");
        }
    }

    #[test]
    fn code_hashes_are_keyed_and_bound_to_the_phone() {
        let h = CodeHasher::new(b"secret-one-secret-one-secret-one");
        let stored = h.hash("+85512345678", "123456");
        assert!(h.verify("+85512345678", "123456", &stored));
        assert!(!h.verify("+85512345678", "123457", &stored));
        assert!(!h.verify("+85512345679", "123456", &stored), "other phone");
        assert!(!h.verify("+85512345678", "123456", "not-hex"));

        let other = CodeHasher::new(b"secret-two-secret-two-secret-two");
        assert!(
            !other.verify("+85512345678", "123456", &stored),
            "other key"
        );
    }
}
