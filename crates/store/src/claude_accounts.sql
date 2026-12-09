-- func: exhaustions
SELECT account_key, until FROM claude_account_exhaustion;

-- func: exhaust
INSERT INTO claude_account_exhaustion(account_key, until) VALUES (@account_key, @until)
ON CONFLICT(account_key) DO UPDATE SET until = MAX(until, excluded.until);

-- func: handoffs
SELECT account_key, until FROM claude_account_handoffs WHERE session = @session;

-- func: record_handoff
INSERT INTO claude_account_handoffs(session, account_key, until) VALUES (@session, @account_key, @until)
ON CONFLICT(session, account_key) DO UPDATE SET until = MAX(until, excluded.until);

-- func: limited
INSERT INTO claude_account_continuations(session) VALUES (@session) ON CONFLICT DO NOTHING;

-- func: needs_continuation
SELECT session FROM claude_account_continuations WHERE session = @session;

-- func: clear_continuation
DELETE FROM claude_account_continuations WHERE session = @session;

-- func: move_guard
SELECT s.archived AS archived, s.account_key AS account_key,
 (SELECT COUNT(*) FROM messages m WHERE m.session = s.id AND m.expired_at IS NULL
   AND m.delivery_state IN ('queued', 'dispatching', 'uncertain')) AS pending
FROM sessions s WHERE s.id = @session;

-- func: last_provider_error
SELECT seq, created_at, json_extract(payload, '$.message.content[0].text') AS text
FROM events
WHERE session = @session AND kind = 'agent_event'
 AND json_extract(payload, '$.type') = 'assistant'
 AND json_extract(payload, '$.message.content[0].text') LIKE 'Claude reported an error:%'
 AND seq > COALESCE((SELECT MAX(seq) FROM events WHERE session = @session AND kind = 'agent_event'
   AND json_extract(payload, '$.type') = 'system'
   AND json_extract(payload, '$.subtype') = 'claude_account_changed'), 0)
ORDER BY seq DESC LIMIT 1;

-- func: success_after
SELECT seq FROM events
WHERE session = @session AND seq > @seq AND kind = 'agent_event'
 AND json_extract(payload, '$.type') = 'result'
 AND json_extract(payload, '$.is_error') IS NOT 1
 AND COALESCE(json_extract(payload, '$.subtype'), '') != 'context_overflow'
LIMIT 1;

-- func: jobs_at_last_result
SELECT json_array_length(b.payload, '$.snapshot.tasks') AS tasks
FROM events b
WHERE b.session = @session AND b.kind = 'agent_event'
 AND json_extract(b.payload, '$.type') = 'background_jobs'
 AND json_extract(b.payload, '$.snapshot.available') = 1
 AND b.seq < (SELECT MAX(r.seq) FROM events r WHERE r.session = @session AND r.kind = 'agent_event'
   AND json_extract(r.payload, '$.type') = 'result')
 AND b.seq > COALESCE((SELECT MAX(seq) FROM events WHERE session = @session AND kind = 'agent_event'
   AND json_extract(payload, '$.type') = 'system'
   AND json_extract(payload, '$.subtype') = 'claude_account_changed'), 0)
ORDER BY b.seq DESC LIMIT 1;
