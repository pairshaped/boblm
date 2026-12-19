-- func: successor
SELECT replacement FROM session_successors WHERE source = @source;

-- func: predecessor
SELECT source FROM session_successors WHERE replacement = @replacement;

-- func: successor_sources
SELECT source FROM session_successors WHERE source LIKE @prefix || '%';

-- func: request
INSERT INTO cross_handoff_requests(session, source_reset, agent, model, effort, account_key, instruction)
SELECT @session, @source_reset, @agent, @model, @effort, @account_key, @instruction
WHERE EXISTS (SELECT 1 FROM sessions WHERE id = @session AND archived = 0)
 AND NOT EXISTS (SELECT 1 FROM session_successors WHERE source = @session OR (replacement = @session AND completed_at IS NULL))
ON CONFLICT(session) DO UPDATE SET
 source_reset = excluded.source_reset, agent = excluded.agent, model = excluded.model, effort = excluded.effort,
 account_key = excluded.account_key, instruction = excluded.instruction, reminders = 0, consumed = 0, turn_ended = 0, abandoned = 0
WHERE cross_handoff_requests.abandoned = 1 AND cross_handoff_requests.source_reset != excluded.source_reset;

-- func: requested
SELECT source_reset, agent, model, effort, account_key, instruction, reminders, turn_ended
FROM cross_handoff_requests WHERE session = @session AND abandoned = 0;

-- func: bootstrap
SELECT bootstrap FROM session_successors WHERE replacement = @session AND completed_at IS NULL;

-- func: flow
SELECT outgoing.replacement, incoming.bootstrap, request.instruction, request.turn_ended
FROM (SELECT CAST(@session AS TEXT) AS id) AS chat
LEFT JOIN session_successors outgoing ON outgoing.source = chat.id
LEFT JOIN session_successors incoming ON incoming.replacement = chat.id AND incoming.completed_at IS NULL
LEFT JOIN cross_handoff_requests request ON request.session = chat.id AND request.abandoned = 0;

-- func: link
INSERT INTO session_successors(source, replacement, bootstrap, reply_to) VALUES (@source, @replacement, @bootstrap, @reply_to);

-- func: pending
SELECT m.uuid, m.delivery_state, e.payload FROM messages m JOIN events e ON e.session = m.session
 AND e.kind = 'message_appended' AND json_extract(e.payload, '$.uuid') = m.uuid
WHERE m.session = @source AND m.role = 'user' AND m.expired_at IS NULL
 AND m.delivery_state IN ('queued', 'dispatching', 'uncertain', 'rejected')
 AND m.uuid != (SELECT instruction FROM cross_handoff_requests WHERE session = @source)
ORDER BY m.seq;

-- func: move_message
UPDATE messages SET session = @replacement,
 seq = @seq,
 retry_count = CASE WHEN delivery_state = 'rejected' THEN retry_count ELSE 0 END,
 delivery_state = @delivery_state, created_at = @now
WHERE uuid = @uuid;

-- func: move_attachments
UPDATE attachments SET session = @replacement WHERE session = @source
 AND (message_uuid IS NULL OR message_uuid IN (SELECT uuid FROM messages WHERE session = CAST(@replacement AS TEXT)));

-- func: repoint_children
UPDATE sessions SET
 parent_session_id = CASE WHEN parent_session_id = @source THEN @replacement ELSE parent_session_id END,
 root_session_id = CASE WHEN root_session_id = @source THEN @replacement ELSE root_session_id END
WHERE parent_session_id = @source OR root_session_id = @source;

-- func: repoint_reports
UPDATE subagent_reports SET parent_session = @replacement WHERE parent_session = @source;

-- func: repoint_questions
UPDATE questions SET session = @replacement WHERE session = @source AND retired = 0
 AND (answer IS NULL OR delivery_accepted = 0);

-- func: repoint_schedules
UPDATE schedules SET session = @replacement WHERE session = @source;

-- func: repoint_secrets
UPDATE secret_requests SET session = @replacement WHERE session = @source
;

-- func: repoint_nudges
WITH queued AS MATERIALIZED (
 SELECT result_seq, -ROW_NUMBER() OVER (ORDER BY created_at, result_seq) AS slot
 FROM idle_nudges WHERE session = @source AND state = 'queued'
)
UPDATE idle_nudges SET session = @replacement, result_seq = (
 SELECT slot FROM queued WHERE queued.result_seq = idle_nudges.result_seq)
WHERE session = @source AND state = 'queued';

-- func: copy_difficulty
UPDATE sessions SET difficulty = (
 SELECT difficulty FROM sessions WHERE id = CAST(@source AS TEXT)
) WHERE id = @replacement;

-- func: copy_nudge_preference
UPDATE sessions SET idle_nudge_enabled = @enabled WHERE id = @replacement;

-- func: reconcile_consumed
UPDATE messages SET delivery_state = 'started'
WHERE session = @source AND expired_at IS NULL AND delivery_state IN ('dispatching', 'uncertain', 'queued', 'rejected')
 AND EXISTS (SELECT 1 FROM events e WHERE e.session = messages.session AND e.kind = 'agent_event'
  AND json_extract(e.payload, '$.type') = 'command_lifecycle'
  AND json_extract(e.payload, '$.state') IN ('started', 'completed')
  AND json_extract(e.payload, '$.command_uuid') = messages.uuid)
RETURNING uuid;

-- func: close_request
DELETE FROM cross_handoff_requests WHERE session = @session;

-- func: consume_instruction
UPDATE cross_handoff_requests SET consumed = 1
WHERE session = @session AND instruction = @uuid AND abandoned = 0 AND turn_ended = 0;

-- func: end_instruction_turn
UPDATE cross_handoff_requests SET turn_ended = 1
WHERE session = @session AND consumed = 1 AND turn_ended = 0 AND abandoned = 0;

-- func: suppress_control_report
DELETE FROM subagent_reports WHERE child_session = @session AND result_seq = (
 SELECT MAX(seq) FROM events WHERE session = @session
);

-- func: suppress_control_nudge
DELETE FROM idle_nudges WHERE session = @session AND result_seq = (
 SELECT MAX(seq) FROM events WHERE session = @session
);

-- func: remind
UPDATE cross_handoff_requests SET instruction = @instruction,
 reminders = reminders + 1, consumed = 0, turn_ended = 0 WHERE session = @session AND turn_ended = 1;

-- func: abandon
UPDATE cross_handoff_requests SET abandoned = 1 WHERE session = @session AND turn_ended = 1;

-- func: finish_bootstrap
UPDATE session_successors SET completed_at = @now
WHERE replacement = @session AND bootstrap = @uuid AND completed_at IS NULL RETURNING source;

-- func: recover_control
UPDATE messages SET delivery_state = 'queued', created_at = @now,
 retry_count = 0, expired_at = NULL, expired_from = NULL, expiry_reason = NULL WHERE uuid = @uuid;

-- func: reset_instruction
UPDATE cross_handoff_requests SET consumed = 0 WHERE session = @session AND turn_ended = 0;

-- func: due_for_deletion
SELECT h.source FROM session_successors h JOIN sessions s ON s.id = h.source
WHERE h.completed_at <= @cutoff AND s.archived = 1 ORDER BY h.completed_at;

-- func: starting_replacements
SELECT replacement FROM session_successors JOIN sessions ON id = replacement WHERE completed_at IS NULL;

-- func: links
SELECT source, replacement FROM session_successors ORDER BY source;

-- func: was_replacement
SELECT replacement FROM session_successors JOIN sessions ON id = replacement WHERE replacement = @id;

-- func: fail
UPDATE cross_handoff_requests SET abandoned = 1
WHERE session = @session AND abandoned = 0;

-- func: retire_instruction
UPDATE messages SET delivery_state = 'rejected'
WHERE uuid = @uuid AND delivery_state IN ('queued', 'dispatching', 'uncertain');

-- func: release_waiting
UPDATE messages SET created_at = @now
WHERE session = @session AND expired_at IS NULL AND delivery_state IN ('queued', 'uncertain');
