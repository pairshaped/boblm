-- A deletion reserves its chats durably (ADR 0030): from the moment it has checked that nothing
-- refuses the deletion until it finishes or lets go, no cross-provider handoff or credential save
-- can start on them. The time lets a chat whose deleting process died become usable again.
ALTER TABLE sessions ADD COLUMN deletion_reserved_at INTEGER;

-- A deleted chat's receipt remembers its project, so an agent's retry by ID prefix stays inside
-- the project it was working in.
ALTER TABLE deleted_sessions ADD COLUMN project_id TEXT;
