-- func: last_run
SELECT last_run_at FROM stale_chat_check WHERE singleton = 1;

-- func: record_run
INSERT INTO stale_chat_check (singleton, last_run_at) VALUES (1, @now)
ON CONFLICT(singleton) DO UPDATE SET last_run_at = excluded.last_run_at;

-- func: candidates
SELECT s.id, CASE WHEN s.root_session_id IS NOT NULL OR s.parent_session_id IS NOT NULL THEN 1 ELSE 0 END AS subagent,
 s.archived, s.kept, s.review_flagged,
 COALESCE(MAX(e.created_at), s.created_at) AS last_activity
FROM sessions s LEFT JOIN events e ON e.session = s.id
WHERE NOT EXISTS (SELECT 1 FROM session_successors h WHERE h.source = s.id)
GROUP BY s.id
ORDER BY s.id;

-- func: set_flag
UPDATE sessions SET review_flagged = @flagged WHERE id = @id AND review_flagged != @flagged;

-- func: set_kept
UPDATE sessions SET kept = @kept WHERE id = @id AND kept != @kept
 AND root_session_id IS NULL AND parent_session_id IS NULL;

-- func: state
SELECT review_flagged, kept FROM sessions WHERE id = @id;

-- func: clear_flag
UPDATE sessions SET review_flagged = 0 WHERE id = @id AND review_flagged = 1;
