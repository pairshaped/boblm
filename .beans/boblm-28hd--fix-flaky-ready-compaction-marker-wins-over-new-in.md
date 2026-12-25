---
# boblm-28hd
title: Fix flaky ready_compaction_marker_wins_over_new_input under load
status: todo
type: bug
created_at: 2026-12-25T18:36:39Z
updated_at: 2026-12-25T18:36:39Z
---

runner::session::ready_compaction_marker_wins_over_new_input timed out in bin/check four times on 2026-12-25 (once during boblm-hnux, three times during boblm-s5q9), each with the machine at a load average around 20. It passes alone and with RUST_TEST_THREADS=4. Suspected cause: a 3-second wait in the test. Confirm, then make the test wait on the event instead of wall-clock time.
