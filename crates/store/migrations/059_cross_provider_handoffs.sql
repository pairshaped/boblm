CREATE TABLE cross_handoff_requests (
    session TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    source_reset INTEGER NOT NULL,
    agent TEXT NOT NULL,
    model TEXT NOT NULL,
    effort TEXT,
    account_key TEXT NOT NULL,
    instruction TEXT NOT NULL,
    reminders INTEGER NOT NULL DEFAULT 0,
    consumed INTEGER NOT NULL DEFAULT 0,
    turn_ended INTEGER NOT NULL DEFAULT 0,
    abandoned INTEGER NOT NULL DEFAULT 0
) STRICT;

-- This directory survives deletion of either transcript. A retained ID can still name a successor.
CREATE TABLE session_successors (
    source TEXT PRIMARY KEY NOT NULL,
    replacement TEXT UNIQUE NOT NULL,
    bootstrap TEXT UNIQUE NOT NULL,
    reply_to TEXT,
    completed_at INTEGER
) STRICT;
CREATE INDEX session_successors_prune ON session_successors(completed_at);

-- Carry a subagent's current round across the provider change. A new parent ping supersedes it.
CREATE TABLE cross_handoff_rounds (
    session TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    round_seq INTEGER NOT NULL,
    tokens INTEGER NOT NULL,
    calls INTEGER NOT NULL,
    paused INTEGER NOT NULL
) STRICT;

ALTER TABLE sessions ADD COLUMN difficulty TEXT;
UPDATE sessions SET difficulty = (
    SELECT CASE WHEN json_valid(arguments) THEN json_extract(arguments, '$.difficulty') END
    FROM peer_spawn_requests WHERE request_id = sessions.id
) WHERE role = 'implementer';
