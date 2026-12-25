-- A chat started with an explicit account stays on it: no automatic account move or
-- cross-provider handoff applies (ADR 0058).
ALTER TABLE sessions ADD COLUMN account_pinned INTEGER NOT NULL DEFAULT 0
 CONSTRAINT boolean CHECK (account_pinned IN (0, 1));
