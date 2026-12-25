-- Remember which provider account paid for each model call, so the usage report can tell
-- OpenAI API spend from the Codex plan even after the chat is deleted. Additive: live old
-- runners keep inserting events and the trigger fills the account (ADR 0040).
ALTER TABLE usage_model_call ADD COLUMN account_key TEXT;
UPDATE usage_model_call SET account_key = (
 SELECT s.account_key FROM sessions s WHERE s.id = usage_model_call.session
);
DROP TRIGGER usage_model_call_after_event;
CREATE TRIGGER usage_model_call_after_event AFTER INSERT ON events
WHEN NEW.kind = 'agent_event'
 AND (
  (json_extract(NEW.payload, '$.type') = 'assistant'
   AND json_type(NEW.payload, '$.message.usage') = 'object')
  OR json_extract(NEW.payload, '$.type') = 'token_usage'
 )
BEGIN
 INSERT INTO usage_model_call(
  session, call_id, provider, model, day,
  input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, last_seq, created_at, account_key)
 SELECT NEW.session,
  CASE WHEN json_extract(NEW.payload, '$.type') = 'assistant'
   THEN COALESCE(NULLIF(json_extract(NEW.payload, '$.message.id'), ''), printf('event:%d', NEW.seq))
   ELSE printf('event:%d', NEW.seq) END,
  s.agent,
  COALESCE(json_extract(NEW.payload, '$.model'), json_extract(NEW.payload, '$.message.model'), 'unknown'),
  date(NEW.created_at / 1000, 'unixepoch'),
  CASE WHEN json_extract(NEW.payload, '$.type') = 'token_usage'
   THEN COALESCE(json_extract(NEW.payload, '$.input_tokens'), 0)
   ELSE COALESCE(json_extract(NEW.payload, '$.message.usage.input_tokens'), 0) END,
  CASE WHEN json_extract(NEW.payload, '$.type') = 'token_usage'
   THEN COALESCE(json_extract(NEW.payload, '$.cached_input_tokens'), 0)
   ELSE COALESCE(json_extract(NEW.payload, '$.message.usage.cache_read_input_tokens'), 0) END,
  CASE WHEN json_extract(NEW.payload, '$.type') = 'token_usage'
   THEN COALESCE(json_extract(NEW.payload, '$.cache_write_input_tokens'), 0)
   ELSE COALESCE(json_extract(NEW.payload, '$.message.usage.cache_creation_input_tokens'), 0) END,
  CASE WHEN json_extract(NEW.payload, '$.type') = 'token_usage'
   THEN COALESCE(json_extract(NEW.payload, '$.output_tokens'), 0)
   ELSE COALESCE(json_extract(NEW.payload, '$.message.usage.output_tokens'), 0) END,
  NEW.seq, NEW.created_at, s.account_key
 FROM sessions s WHERE s.id = NEW.session
 ON CONFLICT(session, call_id) DO UPDATE SET
  provider = excluded.provider,
  model = excluded.model,
  day = excluded.day,
  input_tokens = excluded.input_tokens,
  cache_read_tokens = excluded.cache_read_tokens,
  cache_write_tokens = excluded.cache_write_tokens,
  output_tokens = excluded.output_tokens,
  last_seq = excluded.last_seq,
  created_at = excluded.created_at,
  account_key = excluded.account_key
 WHERE excluded.last_seq >= usage_model_call.last_seq;
END;
