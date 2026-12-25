---
# boblm-6xak
title: Explain the gap between OpenAI-reported and estimated API spend
status: todo
type: bug
created_at: 2026-12-25T18:37:58Z
updated_at: 2026-12-25T18:37:58Z
---

Right after f537855 went live on 2026-12-25, account_usage showed .66 reported by OpenAI for BobLM's key this cycle against a /run/current-system/sw/bin/bash.77 BobLM estimate. Find out where the difference comes from: calls with no session (web_search on the API grant?), chats deleted before migration 064 being attributed to the plan, missing cache-write or reasoning tokens, or wrong API_PRICES. Then fix the estimate or label what it leaves out.
