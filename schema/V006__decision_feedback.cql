-- V006: farmer feedback on advice (FR-10, tech spec §6.2 POST /v1/decisions/{decision_id}/feedback).
-- decision_log.feedback (V001) holds the action; the note, who answered and when are kept beside
-- it for model training.
ALTER TABLE decision_log ADD feedback_note text;
ALTER TABLE decision_log ADD feedback_by uuid;
ALTER TABLE decision_log ADD feedback_at timestamp;

-- A rejected or snoozed decision holds back advice of its kind for the field until hold_until,
-- so the loop does not repeat it right away. hold_repeat (snooze) gives the advice again once the
-- hold ends, if the model still proposes it; a rejected one comes back only when the advice changes.
ALTER TABLE field_state ADD hold_kind text;
ALTER TABLE field_state ADD hold_until timestamp;
ALTER TABLE field_state ADD hold_repeat boolean;
