-- Provider-reported API spend for one billing cycle, cached so the Account usage screen and
-- agents read it without calling the provider (ADR 0059). One row per API account key.
-- error_cycle_start is the cycle the last failed poll was for, so one cycle's error never
-- shows as another's. Additive: no existing table or trigger changes (ADR 0040).
CREATE TABLE provider_spend (
 account_key TEXT PRIMARY KEY,
 cycle_start INTEGER NOT NULL,
 spend_usd REAL,
 scope TEXT CHECK (scope IS NULL OR scope IN ('key', 'organization')),
 reported_at INTEGER,
 checked_at INTEGER NOT NULL,
 error TEXT,
 error_cycle_start INTEGER
) STRICT;
