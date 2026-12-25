-- func: last_run
SELECT last_run_at FROM stale_chat_check WHERE singleton = 1;

-- func: record_run
INSERT INTO stale_chat_check (singleton, last_run_at) VALUES (1, @now)
ON CONFLICT(singleton) DO UPDATE SET last_run_at = excluded.last_run_at;

-- func: candidates
SELECT s.id,
 CASE WHEN s.root_session_id IS NOT NULL OR s.parent_session_id IS NOT NULL THEN 1 ELSE 0 END AS subagent,
 s.archived, s.kept, s.review_flagged,
 CAST(COALESCE(MAX(s.created_at, s.activity_at), 0) AS INTEGER) AS last_activity
FROM sessions s
WHERE NOT EXISTS (SELECT 1 FROM session_successors h WHERE h.source = s.id)
ORDER BY s.id;

-- func: set_flag
UPDATE sessions SET review_flagged = @flagged WHERE id = @id AND review_flagged != @flagged;

-- func: flag_if_stale
UPDATE sessions SET review_flagged = 1
WHERE id = @id AND review_flagged = 0 AND kept = 0
 AND root_session_id IS NULL AND parent_session_id IS NULL
 AND MAX(created_at, activity_at) <= CAST(@cutoff AS INTEGER)
 AND NOT EXISTS (SELECT 1 FROM session_successors h WHERE h.source = sessions.id)
 AND NOT EXISTS (SELECT 1 FROM questions q WHERE q.session = sessions.id AND q.retired = 0 AND q.answer IS NULL AND q.discuss_later = 0)
 AND (archived = 1 OR NOT EXISTS (SELECT 1 FROM messages m WHERE m.session = sessions.id
      AND m.delivery_state IN ('queued', 'dispatching', 'uncertain') AND m.expired_at IS NULL));

-- func: stale_now
SELECT COUNT(*) FROM sessions
WHERE id = @id AND MAX(created_at, activity_at) <= CAST(@cutoff AS INTEGER)
 AND NOT EXISTS (SELECT 1 FROM session_successors h WHERE h.source = sessions.id)
 AND NOT EXISTS (SELECT 1 FROM questions q WHERE q.session = sessions.id AND q.retired = 0 AND q.answer IS NULL AND q.discuss_later = 0)
 AND (archived = 1 OR NOT EXISTS (SELECT 1 FROM messages m WHERE m.session = sessions.id
      AND m.delivery_state IN ('queued', 'dispatching', 'uncertain') AND m.expired_at IS NULL));

-- func: set_kept
UPDATE sessions SET kept = @kept WHERE id = @id AND kept != @kept
 AND root_session_id IS NULL AND parent_session_id IS NULL;

-- func: state
SELECT review_flagged, kept FROM sessions WHERE id = @id;

-- func: clear_flag
UPDATE sessions SET review_flagged = 0 WHERE id = @id AND review_flagged = 1;
