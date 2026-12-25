-- A throwaway chat is deleted when it would be archived (ADR 0056).
ALTER TABLE sessions ADD COLUMN throwaway INTEGER NOT NULL DEFAULT 0
 CONSTRAINT boolean CHECK (throwaway IN (0, 1));
