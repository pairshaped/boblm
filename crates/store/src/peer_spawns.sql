-- func: lookup
SELECT caller, arguments, resolved FROM peer_spawn_requests WHERE request_id = @request_id;

-- func: receipt
INSERT INTO peer_spawn_requests (request_id, caller, arguments, resolved) VALUES (@request_id, @caller, @arguments, @resolved);

-- func: open_provider_members
SELECT s.account_key, s.agent, s.model, s.role
FROM sessions s
WHERE s.archived = 0;

-- func: save_difficulty
UPDATE sessions SET difficulty = CASE WHEN json_valid(@arguments)
 THEN json_extract(@arguments, '$.difficulty') END
WHERE id = @id AND role = 'implementer';
