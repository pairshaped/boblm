-- Stale chat review (ADR 0057). A flagged top-level chat waits for the owner's decision; a kept
-- chat is never flagged. Both are cleared or set only by the owner and by new activity.
ALTER TABLE sessions ADD COLUMN review_flagged INTEGER NOT NULL DEFAULT 0
 CONSTRAINT boolean CHECK (review_flagged IN (0, 1));
ALTER TABLE sessions ADD COLUMN kept INTEGER NOT NULL DEFAULT 0
 CONSTRAINT boolean CHECK (kept IN (0, 1));

-- When the stale-chat check last ran, so a restart neither skips a run nor repeats one.
CREATE TABLE stale_chat_check (
 singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
 last_run_at INTEGER NOT NULL
) STRICT;

-- Widen the list event vocabulary with review_changed.
CREATE TABLE session_list_events_new (
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 session TEXT NOT NULL,
 kind TEXT NOT NULL CHECK (kind IN ('created', 'renamed', 'archived', 'state_summary', 'deleted', 'subagents_changed', 'questions_changed', 'idle_nudge_changed', 'review_changed')),
 payload TEXT NOT NULL CHECK (json_valid(payload)),
 created_at INTEGER NOT NULL
) STRICT;
INSERT INTO session_list_events_new SELECT * FROM session_list_events;
DELETE FROM sqlite_sequence WHERE name = 'session_list_events_new';
INSERT INTO sqlite_sequence (name, seq)
SELECT 'session_list_events_new', seq FROM sqlite_sequence WHERE name = 'session_list_events';
DROP TABLE session_list_events;
ALTER TABLE session_list_events_new RENAME TO session_list_events;
