-- V011: what each delivered notification was about, for the app's Alerts list (FR-12).

-- advice (a decision, also in the feed) | valve (a valve that did not answer).
-- Empty on notifications sent before V011: the app then shows them as field alerts.
ALTER TABLE notifications_by_farmer ADD kind text;
-- The field it is about.
ALTER TABLE notifications_by_farmer ADD field_id uuid;
-- The text under the title, as the push or SMS carried it.
ALTER TABLE notifications_by_farmer ADD body text;
