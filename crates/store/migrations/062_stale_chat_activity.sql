-- The stale-chat check (ADR 0057) measures a chat's real activity: messages, agent turns and
-- lifecycle, questions, and archive or reopen. State summaries, delivery changes, usage and
-- stream deltas are noise that every account usage refresh and status change appends, so they
-- never count. A trigger keeps the time on the chat's row, which reads in constant time and is
-- kept up by runner processes that predate this release.
ALTER TABLE sessions ADD COLUMN activity_at INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER record_chat_activity AFTER INSERT ON events
WHEN NEW.kind IN ('message_appended', 'questions_changed', 'archive_changed')
 OR (NEW.kind = 'agent_event'
     AND json_extract(NEW.payload, '$.type') IN ('assistant', 'user', 'result', 'command_lifecycle'))
BEGIN
 UPDATE sessions SET activity_at = MAX(activity_at, NEW.created_at) WHERE id = NEW.session;
END;

UPDATE sessions SET activity_at = COALESCE((
 SELECT MAX(e.created_at) FROM events e
 WHERE e.session = sessions.id
  AND (e.kind IN ('message_appended', 'questions_changed', 'archive_changed')
       OR (e.kind = 'agent_event'
           AND json_extract(e.payload, '$.type') IN ('assistant', 'user', 'result', 'command_lifecycle')))), 0);

-- A retry of an archive request on a throwaway chat that is already deleted still succeeds.
ALTER TABLE deleted_sessions ADD COLUMN throwaway INTEGER NOT NULL DEFAULT 0
 CONSTRAINT boolean CHECK (throwaway IN (0, 1));

-- A deleted subagent's undelivered reports have nowhere to go; deletion now removes them.
DELETE FROM subagent_reports WHERE child_session IN (SELECT id FROM deleted_sessions);
