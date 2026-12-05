//! `GET /v1/decisions/{decision_id}` and `GET /v1/fields/{field_id}/decisions` (FR-09): a
//! decision with its reasons, safety checks and the soil moisture behind it, and a field's
//! history.
//!
//! `POST /v1/decisions/{decision_id}/feedback` (FR-10, tech spec §6.2): the farmer accepts,
//! rejects or snoozes advice from their feed.
//!
//! The answer is stored with the decision for model training (Q12) and shown in the feed. When it
//! answers the field's latest decision, rejecting or snoozing holds that kind of advice back for a
//! while, so the loop does not give it again right away; accepting lifts such a hold.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Datelike, Duration, Utc};
use farm_common::{
    db::{
        Feedback, HoldChange, LoggedDecision, OUTBREAK_ALERT, ReviewItem, WEATHER_ALERT, month_key,
        timeuuid_time,
    },
    model::{FieldState, Hold, Proposal, guard, manual_device_id},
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
    // "This advice is wrong" with a note goes to the farm's agronomist (FR-15).
    if let (Action::Reject, Some(note), Some(farm_id)) =
        (req.action, note, state.as_ref().and_then(|s| s.farm_id))
        && let Some(d) = app.store.feed_decision(user.user_id, decision_id).await?
    {
        app.store
            .queue_review(&ReviewItem {
                farm_id,
                decision_id,
                field_id: decision.field_id,
                farmer_id: Some(user.user_id),
                why: "farmer_reported".into(),
                note: Some(note.to_owned()),
                title: d.title,
                reason: d.reason,
                confidence: d.log.confidence,
            })
            .await?;
    }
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

// ---- Reading decisions (FR-09) ----

/// The metric soil sensors and manual readings store moisture under.
const SOIL_MOISTURE: &str = "soil_moisture";

/// The parts of a decision's `inputs` (farm-engine `field_loop.rs`) the app shows.
#[derive(Deserialize, Default)]
struct Inputs {
    rain_12h_mm: Option<f32>,
    water_used_today: Option<f32>,
}

/// What `decision_log.output` holds for a weather alert.
#[derive(Deserialize)]
struct AlertOutput {
    reason: String,
}

/// A decision as the app shows it.
#[derive(Debug, Serialize)]
pub struct DecisionView {
    decision_id: Uuid,
    decided_at: Option<DateTime<Utc>>,
    kind: String,
    /// `irrigate` (water now), `auto` (watered automatically), `wait`, `weather` (a severe
    /// weather alert, UC-4), or `other` for a proposal this API does not know.
    action: &'static str,
    litres: Option<f32>,
    confidence: f32,
    reason: String,
    model_version: String,
    /// The safety guard's result (`farm_common::model::guard`).
    guard: String,
    /// The guard's checks this decision passed, in order.
    checks_passed: &'static [&'static str],
    /// The farmer's answer: `accept`, `reject` or `snooze`.
    feedback: Option<String>,
    rain_12h_mm: Option<f32>,
    water_used_today: Option<f32>,
}

impl DecisionView {
    pub fn new(log: &LoggedDecision) -> Self {
        let proposal = log
            .output
            .as_deref()
            .and_then(|o| serde_json::from_str::<Proposal>(o).ok());
        let inputs: Inputs = log
            .inputs
            .as_deref()
            .and_then(|i| serde_json::from_str(i).ok())
            .unwrap_or_default();
        let alert_action = match log.kind.as_str() {
            WEATHER_ALERT => Some("weather"),
            OUTBREAK_ALERT => Some("outbreak"),
            _ => None,
        };
        let alert = alert_action.zip(
            log.output
                .as_deref()
                .and_then(|o| serde_json::from_str::<AlertOutput>(o).ok()),
        );
        let (action, litres, reason) = match (alert, proposal) {
            (Some((action, a)), _) => (action, None, a.reason),
            (None, proposal) => match proposal {
                Some(Proposal::Irrigate { litres, reason, .. })
                    if log.guard_result == guard::AUTOMATE =>
                {
                    ("auto", Some(litres), reason)
                }
                Some(Proposal::Irrigate { litres, reason, .. }) => {
                    ("irrigate", Some(litres), reason)
                }
                Some(Proposal::Wait { reason, .. }) => ("wait", None, reason),
                None => ("other", None, String::new()),
            },
        };
        Self {
            decision_id: log.decision_id,
            decided_at: timeuuid_time(log.decision_id),
            kind: log.kind.clone(),
            action,
            litres,
            confidence: log.confidence,
            reason,
            model_version: log.model_version.clone(),
            guard: log.guard_result.clone(),
            checks_passed: guard::passed(&log.guard_result),
            feedback: log.feedback.clone(),
            rain_12h_mm: inputs.rain_12h_mm,
            water_used_today: inputs.water_used_today,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct MoisturePoint {
    /// End of the hour.
    at: DateTime<Utc>,
    /// Mean of the readings in that hour, percent, one decimal.
    pct: f32,
}

#[derive(Debug, PartialEq, Serialize)]
struct Target {
    low: f32,
    high: f32,
}

/// The target band a decision logged in its inputs (`target_low`, `target_high`).
fn logged_target(inputs: Option<&str>) -> Option<Target> {
    let v: serde_json::Value = serde_json::from_str(inputs?).ok()?;
    Some(Target {
        low: v.get("target_low")?.as_f64()? as f32,
        high: v.get("target_high")?.as_f64()? as f32,
    })
}

#[derive(Serialize)]
struct DecisionDetail {
    #[serde(flatten)]
    decision: DecisionView,
    field_id: Uuid,
    title: String,
    /// The feed item's status: `new`, `accepted`, `rejected` or `snoozed`.
    status: String,
    /// The field's target moisture band now.
    target: Option<Target>,
    /// Soil moisture in the 24 hours up to the decision, by hour; hours without a reading are
    /// left out.
    moisture_24h: Vec<MoisturePoint>,
}

/// Hourly means of `readings` in the 24 hours up to `end`.
pub fn hourly(readings: &[(DateTime<Utc>, f32)], end: DateTime<Utc>) -> Vec<MoisturePoint> {
    let start = end - Duration::hours(24);
    let mut sums = [(0.0_f32, 0_u32); 24];
    for &(ts, value) in readings {
        if ts <= start || ts > end {
            continue;
        }
        let hour =
            usize::try_from((ts - start - Duration::nanoseconds(1)).num_hours()).unwrap_or(0);
        let slot = &mut sums[hour.min(23)];
        slot.0 += value;
        slot.1 += 1;
    }
    sums.iter()
        .zip(1_i64..)
        .filter(|((_, n), _)| *n > 0)
        .map(|(&(sum, n), h)| MoisturePoint {
            at: start + Duration::hours(h),
            pct: (sum / n as f32 * 10.0).round() / 10.0,
        })
        .collect()
}

/// The field's soil moisture readings (its soil sensors and readings entered by hand) in the
/// 24 hours up to `end`, by hour.
async fn moisture_24h(
    app: &AppState,
    field_id: Uuid,
    end: DateTime<Utc>,
) -> anyhow::Result<Vec<MoisturePoint>> {
    let start = end - Duration::hours(24);
    let mut devices: Vec<Uuid> = app
        .store
        .field_devices(field_id)
        .await?
        .into_iter()
        .filter(|(_, kind)| kind == "soil")
        .map(|(id, _)| id)
        .collect();
    devices.push(manual_device_id(field_id));
    let mut days = vec![start.date_naive(), end.date_naive()];
    days.dedup();
    let reads = devices.iter().flat_map(|&device| {
        days.iter()
            .map(move |&day| app.store.readings_since(device, day, start))
    });
    let points: Vec<(DateTime<Utc>, f32)> = futures::future::try_join_all(reads)
        .await?
        .into_iter()
        .flatten()
        .filter(|(_, metric, _)| metric == SOIL_MOISTURE)
        .map(|(ts, _, value)| (ts, value))
        .collect();
    Ok(hourly(&points, end))
}

/// One decision from the caller's feed, with what the app needs to explain it. 404 for a
/// decision that is not in the caller's feed.
pub async fn detail(
    State(app): State<AppState>,
    user: AuthUser,
    Path(decision_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    user.require(&[Role::Farmer, Role::Manager])?;
    let d = app
        .store
        .feed_decision(user.user_id, decision_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let end = timeuuid_time(decision_id).unwrap_or_else(Utc::now);
    let (state, moisture) = tokio::try_join!(
        app.store.field_state(d.field_id),
        moisture_24h(&app, d.field_id, end),
    )?;
    // The band the rules aimed for when they decided; older decisions did not log it, so those
    // fall back to the field's own thresholds.
    let target = logged_target(d.log.inputs.as_deref()).or_else(|| {
        state.and_then(|s| {
            Some(Target {
                low: *s.thresholds.get("moisture_low")?,
                high: *s.thresholds.get("moisture_high")?,
            })
        })
    });
    Ok(Json(DecisionDetail {
        decision: DecisionView::new(&d.log),
        field_id: d.field_id,
        title: d.title,
        status: d.status,
        target,
        moisture_24h: moisture,
    })
    .into_response())
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    #[serde(default = "default_history")]
    limit: usize,
}

fn default_history() -> usize {
    20
}

/// The months a field's history is read from, newest first: this one and the last.
fn history_months(now: DateTime<Utc>) -> [String; 2] {
    let last_month = now.with_day(1).unwrap_or(now) - Duration::days(1);
    [month_key(now), month_key(last_month)]
}

/// A field's decisions from this month and the last, newest first: for its farmer, or an
/// agronomist who advises the farm.
pub async fn field_decisions(
    State(app): State<AppState>,
    user: AuthUser,
    Path(field_id): Path<Uuid>,
    Query(q): Query<HistoryQuery>,
) -> Result<Response, ApiError> {
    user.require(&[Role::Farmer, Role::Manager, Role::Agronomist])?;
    match app.store.field_state(field_id).await? {
        Some(s) if app.auth.can_see_field(&user, &s).await? => {}
        _ => return Err(ApiError::not_found()),
    }
    let logs = app
        .store
        .field_decisions(field_id, &history_months(Utc::now()), q.limit.clamp(1, 50))
        .await?;
    let items: Vec<DecisionView> = logs.iter().map(DecisionView::new).collect();
    Ok(Json(serde_json::json!({ "items": items })).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_band_comes_from_the_decision_inputs() {
        let inputs = r#"{"stage":"tillering","target_low":25.0,"target_high":35.0}"#;
        assert_eq!(
            logged_target(Some(inputs)),
            Some(Target {
                low: 25.0,
                high: 35.0
            })
        );
        assert_eq!(
            logged_target(Some(r#"{"area_ha":1.0}"#)),
            None,
            "older decisions"
        );
        assert_eq!(logged_target(Some("not json")), None);
        assert_eq!(logged_target(None), None);
    }
    use chrono::TimeZone;

    #[test]
    fn moisture_is_averaged_by_hour_over_the_last_day() {
        let end = Utc
            .with_ymd_and_hms(2026, 12, 4, 12, 0, 0)
            .single()
            .expect("date");
        let at = |h: i64, m: i64| end - Duration::hours(h) + Duration::minutes(m);
        let points = hourly(
            &[
                (at(25, 0), 50.0),  // more than a day before: left out
                (at(24, 0), 50.0),  // exactly a day before: left out
                (at(24, 10), 30.0), // first hour
                (at(24, 50), 31.0),
                (at(1, 0), 20.04), // the hour ending at `at(1, 0)`
                (at(0, 0), 18.0),  // the decision's own time: last hour
                (at(0, 5), 99.0),  // after the decision: left out
            ],
            end,
        );
        assert_eq!(
            points,
            [
                MoisturePoint {
                    at: at(23, 0),
                    pct: 30.5
                },
                MoisturePoint {
                    at: at(1, 0),
                    pct: 20.0
                },
                MoisturePoint { at: end, pct: 18.0 },
            ]
        );
    }

    #[test]
    fn a_view_says_what_the_decision_asked_for() {
        let log = |output: &str, guard: &str| LoggedDecision {
            decision_id: Uuid::now_v1(&[1; 6]),
            kind: "irrigate".into(),
            inputs: Some(r#"{"rain_12h_mm":0.4,"water_used_today":300}"#.into()),
            output: Some(output.into()),
            confidence: 0.9,
            model_version: "baseline-1".into(),
            guard_result: guard.into(),
            feedback: None,
        };
        let water = r#"{"kind":"irrigate","litres":1100,"confidence":0.9,"reason":"Dry"}"#;
        let v = DecisionView::new(&log(water, guard::AUTOMATION_OFF));
        assert_eq!(
            (v.action, v.litres, v.reason.as_str()),
            ("irrigate", Some(1100.0), "Dry")
        );
        assert_eq!(
            v.checks_passed,
            [
                guard::DAILY_WATER_CAP,
                guard::RAIN_FORECAST,
                guard::STALE_DATA
            ]
        );
        assert_eq!(
            (v.rain_12h_mm, v.water_used_today),
            (Some(0.4), Some(300.0))
        );
        assert!(v.decided_at.is_some());

        assert_eq!(
            DecisionView::new(&log(water, guard::AUTOMATE)).action,
            "auto"
        );
        let wait = r#"{"kind":"wait","confidence":0.8,"reason":"Rain coming"}"#;
        let v = DecisionView::new(&log(wait, guard::NOT_AN_ACTION));
        assert_eq!((v.action, v.litres), ("wait", None));
        assert!(v.checks_passed.is_empty());
        assert_eq!(
            DecisionView::new(&log("{}", guard::AUTOMATE)).action,
            "other"
        );

        // A severe weather alert (UC-4) shows its advice as the reason.
        let alert = LoggedDecision {
            kind: WEATHER_ALERT.into(),
            ..log(
                r#"{"kind":"weather_alert","alerts":[],"title":"Storm in 3 h","reason":"Wind up to 60 km/h."}"#,
                guard::NOT_AN_ACTION,
            )
        };
        let v = DecisionView::new(&alert);
        assert_eq!(
            (v.action, v.litres, v.reason.as_str()),
            ("weather", None, "Wind up to 60 km/h.")
        );
        // So does a pest reported nearby (card #30).
        let outbreak = LoggedDecision {
            kind: OUTBREAK_ALERT.into(),
            ..log(
                r#"{"kind":"outbreak_alert","pests":[],"title":"Stem borer reported nearby","reason":"Check your plants today."}"#,
                guard::NOT_AN_ACTION,
            )
        };
        let v = DecisionView::new(&outbreak);
        assert_eq!(
            (v.action, v.reason.as_str()),
            ("outbreak", "Check your plants today.")
        );
    }

    #[test]
    fn history_reads_this_month_and_the_last() {
        let jan = Utc
            .with_ymd_and_hms(2027, 1, 1, 0, 30, 0)
            .single()
            .expect("date");
        assert_eq!(
            history_months(jan),
            ["2027-01".to_owned(), "2026-12".to_owned()]
        );
    }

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
            weather_alerts: Default::default(),
            outbreak_alerts: Default::default(),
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
