---
# boblm-k9tf
title: Planner-led chat routing
status: completed
type: task
priority: normal
created_at: 2026-12-20T17:39:55Z
updated_at: 2026-12-20T17:49:49Z
---

Use planner roots, implementer and reviewer subagents, and medium or high effort based on complexity. Align the shared workflows and verify routing and new chat defaults.


## Summary of Changes

Planner roots and implementer subagents now default to medium and use high for hard work. BobLM selects the model at launch. Reviewer routing stays unchanged. Updated the shared instructions, profiles, Beanflow, Reviewflow and sports coordination rules. Verified with bin/check, independent review and a dev-instance Playwright check of the default and manual override. Deployment needs a clean committed build.
