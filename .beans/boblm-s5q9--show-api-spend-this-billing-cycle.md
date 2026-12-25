---
# boblm-s5q9
title: Show API spend this billing cycle
status: todo
type: feature
priority: normal
created_at: 2026-11-22T01:02:34Z
updated_at: 2026-11-22T01:07:20Z
---

Show per-account spend on the Account usage screen for the monthly cycle anchored to each subscription renewal.


Use actual provider-reported API costs for OpenAI and Claude API A. Exclude Claude B. The owner reports that the last Claude A subscription payment was October 26, 2026. Use the 26th as its monthly subscription-cycle anchor. The separate Claude API credit grant on the 27th still governs credit exhaustion. Use the 1st for OpenAI.


Deferred at the owner’s request. The existing OpenAI key returned HTTP 403 for organization costs (missing api.usage.read). The Claude A key returned HTTP 401 for cost analytics (organization admin credential required). Resume when the web server has billing access. Show provider-reported costs for the renewal periods above.

Update 2026-12-25: an OpenAI organization Admin key now lives in the owner's user secrets as `OPENAI_ADMIN_KEY` (`~/dotfiles/sops/user-secrets.yaml`), and `GET /v1/organization/costs` returns 200 with it. Read it the way `openai_api_key()` in crates/server/src/web.rs reads the model key, with a new tuning constant. Group spend by project_id or api_key_id. Admin keys can't call models, so model calls keep using the regular key. Never print the key; pass it to HTTP clients through config or stdin, not argv. The OpenAI side is unblocked. Claude cost analytics still needs an admin credential. Start after boblm-hnux lands, since both touch usage reporting.

Update 2026-12-25 (OpenAI half done, uncommitted): the Account usage screen and the
account_usage tool now show OpenAI API spend for the cycle anchored on the 1st (UTC), reported
by the Costs API and scoped to BobLM's own key, beside BobLM's estimate. See ADR 0059.
Still open: the Claude half. Claude API A and B show no spend, because BobLM holds no Anthropic
organization admin credential (the Claude A key returned HTTP 401 for cost analytics). Keep this
Bean open for it, with Claude A's cycle anchored on the 26th and Claude B excluded.
