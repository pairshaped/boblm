-- func: current_round
WITH RECURSIVE parents(id) AS (
 SELECT parent_session_id FROM sessions WHERE id = @session
 UNION ALL
 SELECT h.source FROM session_successors h JOIN parents p ON h.replacement = p.id
), round AS MATERIALIZED (
 SELECT s.name, s.parent_session_id,
  COALESCE((SELECT MAX(e.seq) FROM events e WHERE e.session = s.id
   AND e.kind = 'message_appended'
   AND json_extract(e.payload, '$.sender_session_id') IN (SELECT id FROM parents)), 0) AS round_seq
 FROM sessions s WHERE s.id = @session AND s.parent_session_id IS NOT NULL
)
SELECT round.name, round.parent_session_id, CAST(round.round_seq AS INTEGER) AS round_seq,
 CAST(COALESCE(SUM(c.input_tokens + c.cache_read_tokens + c.cache_write_tokens + c.output_tokens), 0)
   + COALESCE(h.tokens, 0) AS INTEGER) AS tokens,
 CAST(COUNT(c.last_seq) + COALESCE(h.calls, 0) AS INTEGER) AS calls,
 CAST(COALESCE(h.paused, 0) OR EXISTS (
   SELECT 1 FROM subagent_round_pauses p WHERE p.session = @session AND p.round_seq = round.round_seq
 ) AS INTEGER) AS paused,
 CAST(round.round_seq > 0 OR h.session IS NOT NULL AS INTEGER) AS open
FROM round
LEFT JOIN usage_model_call c ON c.session = @session AND c.last_seq > round.round_seq
LEFT JOIN cross_handoff_rounds h ON h.session = @session AND h.round_seq = round.round_seq
GROUP BY round.name, round.parent_session_id, round.round_seq;

-- func: inherit_round
INSERT INTO cross_handoff_rounds(session, round_seq, tokens, calls, paused)
VALUES (@session, @round_seq, @tokens, @calls, @paused);

-- func: pause_round
INSERT INTO subagent_round_pauses(session, round_seq, tokens, calls, max_tokens, max_calls, created_at)
VALUES (@session, @round_seq, @tokens, @calls, @max_tokens, @max_calls, @created_at);

-- func: queue_report
INSERT INTO subagent_reports(child_session, result_seq, parent_session, state, created_at, source_kind, error_message)
SELECT session, seq, @parent_session, 'pending', created_at, 'subagent_runaway_limit', json_extract(payload, '$.message')
FROM events WHERE session = @session AND seq = (SELECT MAX(seq) FROM events WHERE session = @session)
ON CONFLICT(child_session, result_seq) DO UPDATE SET source_kind = excluded.source_kind;
