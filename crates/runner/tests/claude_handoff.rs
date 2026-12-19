use async_trait::async_trait;
use boblm_protocol::{
    Event, LifecycleState, Priority,
    jobs::{BackgroundJob, JobSnapshot},
};
use boblm_runner::{ClaudeHandoff, Driver, DriverFactory, RunningSession, SessionHandle};
use boblm_store::{Session, Store};
use boblm_tuning::claude_accounts::{PlanAccount, switch_target};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;

const A: &str = boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_A;
const B: &str = boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_B;
const CONVERSATION: &str = "19ae6d66-c34f-432c-a001-6bf1847865e9";
struct Child {
    key: String,
    resume: Option<String>,
    events: mpsc::UnboundedSender<Event>,
}
struct Input {
    uuid: String,
    text: String,
    human: bool,
}
struct Factory {
    enabled: bool,
    copies: AtomicUsize,
    copy_attempts: AtomicUsize,
    fail_copy: AtomicBool,
    children: mpsc::UnboundedSender<Child>,
    inputs: mpsc::UnboundedSender<Input>,
}
struct Fake {
    events: mpsc::UnboundedReceiver<Event>,
    inputs: mpsc::UnboundedSender<Input>,
}
#[async_trait]
impl Driver for Fake {
    async fn send(&mut self, uuid: &str, text: &str, _: Option<Priority>) -> io::Result<()> {
        self.inputs
            .send(Input {
                uuid: uuid.into(),
                text: text.into(),
                human: false,
            })
            .map_err(io::Error::other)
    }
    async fn send_with_origin(
        &mut self,
        uuid: &str,
        text: &str,
        _: Option<Priority>,
        human: bool,
    ) -> io::Result<()> {
        self.inputs
            .send(Input {
                uuid: uuid.into(),
                text: text.into(),
                human,
            })
            .map_err(io::Error::other)
    }
    async fn next_event(&mut self) -> Option<Event> {
        self.events.recv().await
    }
    async fn configure(&mut self, _: &str, _: Option<&str>, _: Option<&str>) -> io::Result<()> {
        Ok(())
    }
    async fn abort(&mut self) -> io::Result<()> {
        Ok(())
    }
    async fn shutdown(&mut self) -> io::Result<()> {
        self.events.close();
        Ok(())
    }
    fn wakes_itself_on_background_job_completion(&self) -> bool {
        true
    }
}
#[async_trait]
impl DriverFactory for Factory {
    fn account_id(&self, session: &Session) -> Option<String> {
        Some(session.account_key.as_deref().unwrap_or(A).into())
    }
    async fn spawn(&self, session: &Session) -> io::Result<Box<dyn Driver>> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.children
            .send(Child {
                key: session.account_key.as_deref().unwrap_or(A).into(),
                resume: session.agent_session_id.clone(),
                events: tx,
            })
            .map_err(io::Error::other)?;
        Ok(Box::new(Fake {
            events: rx,
            inputs: self.inputs.clone(),
        }))
    }
    async fn claude_handoff_target(
        &self,
        store: &Store,
        session: &Session,
    ) -> io::Result<Option<ClaudeHandoff>> {
        // The server's own decision, over the same readings and marks: only an account that has
        // run out moves a running chat, never the routing cutoff.
        let reader = store.reader().map_err(io::Error::other)?;
        let marks = reader
            .claude_account_exhaustions()
            .map_err(io::Error::other)?;
        let accounts: Vec<_> = [A, B]
            .into_iter()
            .map(|key| {
                let weekly = reader
                    .account_usage("claude", key)
                    .ok()
                    .flatten()
                    .and_then(|usage| usage.weekly);
                PlanAccount {
                    key,
                    used_percent: weekly.as_ref().map(|weekly| weekly.used_percent),
                    resets_at: weekly.and_then(|weekly| weekly.resets_at),
                    exhausted_until: marks
                        .iter()
                        .find(|(mark, _)| mark == key)
                        .map(|(_, until)| *until),
                }
            })
            .collect();
        let source = session.account_key.as_deref().unwrap_or(A);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0));
        if !self.enabled || switch_target(&accounts, source, &[], now).is_none() {
            return Ok(None);
        }
        Ok(Some(ClaudeHandoff {
            source: A.into(),
            target: B.into(),
            account_id: Some(B.into()),
            source_reset: 4_000_000_000,
        }))
    }
    fn account_move_quiet_period(&self) -> Duration {
        // Tests run in real time; the production period is RUNNER_QUIET_PERIOD (20 seconds).
        Duration::ZERO
    }
    async fn copy_claude_transcript(&self, session: &Session, target: &str) -> io::Result<()> {
        assert_eq!(session.agent_session_id.as_deref(), Some(CONVERSATION));
        assert_eq!(target, B);
        self.copy_attempts.fetch_add(1, Ordering::SeqCst);
        if self.fail_copy.load(Ordering::SeqCst) {
            return Err(io::Error::other("the destination home is read-only"));
        }
        self.copies.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
struct Harness {
    _dir: tempfile::TempDir,
    store: Store,
    factory: Arc<Factory>,
    children: mpsc::UnboundedReceiver<Child>,
    inputs: mpsc::UnboundedReceiver<Input>,
}
impl Harness {
    fn new(enabled: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("test.sqlite")).unwrap();
        store.create_session("s", "/fake", 1).unwrap();
        store.set_agent_session("s", CONVERSATION).unwrap();
        let (children, child_rx) = mpsc::unbounded_channel();
        let (inputs, input_rx) = mpsc::unbounded_channel();
        Self {
            _dir: dir,
            store,
            factory: Arc::new(Factory {
                enabled,
                copies: AtomicUsize::new(0),
                copy_attempts: AtomicUsize::new(0),
                fail_copy: AtomicBool::new(false),
                children,
                inputs,
            }),
            children: child_rx,
            inputs: input_rx,
        }
    }
    async fn start(&self) -> RunningSession {
        RunningSession::start(self.store.clone(), "s", self.factory.clone())
            .await
            .unwrap()
    }
    async fn child(&mut self) -> Child {
        tokio::time::timeout(Duration::from_secs(10), self.children.recv())
            .await
            .unwrap()
            .unwrap()
    }
    async fn input(&mut self) -> Input {
        tokio::time::timeout(Duration::from_secs(10), self.inputs.recv())
            .await
            .unwrap()
            .unwrap()
    }
    fn copies(&self) -> usize {
        self.factory.copies.load(Ordering::SeqCst)
    }
    async fn moved(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if self.store.reader().unwrap().sessions().unwrap()[0]
                    .account_key
                    .as_deref()
                    == Some(B)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
}
fn usage(used: f64) -> Event {
    Event::Usage {
        five_hour: None,
        context: None,
        credits: None,
        weekly: Some(boblm_protocol::usage::AllowanceUsage {
            used_percent: used,
            resets_at: Some(4_000_000_000),
        }),
    }
}
fn ack(child: &Child, input: &Input) {
    child
        .events
        .send(Event::CommandLifecycle {
            command_uuid: input.uuid.clone(),
            state: LifecycleState::Started,
        })
        .unwrap();
}
fn result(child: &Child) {
    child
        .events
        .send(Event::Result {
            subtype: None,
            is_error: Some(false),
        })
        .unwrap();
}
async fn wait(client: &SessionHandle, predicate: impl Fn(&boblm_runner::Status) -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if predicate(&client.status().await.unwrap()) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn claude_handoff_waits_for_turn_and_jobs_then_resumes_the_same_conversation() {
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("2b3cdc59-57ef-4d7b-8d51-a7cb01e3276f", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    first.events.send(usage(100.0)).unwrap();
    first
        .events
        .send(Event::BackgroundJobs {
            snapshot: JobSnapshot {
                available: true,
                tasks: vec![BackgroundJob {
                    id: "job".into(),
                    command: "tests".into(),
                    agent_key: None,
                }],
            },
        })
        .unwrap();
    wait(&client, |s| {
        s.turn_active
            && s.dispatching == 0
            && s.jobs.as_ref().is_some_and(|jobs| jobs.tasks.len() == 1)
    })
    .await;
    assert_eq!(h.copies(), 0);
    result(&first);
    wait(&client, |s| {
        !s.turn_active && s.jobs.as_ref().is_some_and(|jobs| jobs.tasks.len() == 1)
    })
    .await;
    assert_eq!(h.copies(), 0);
    // Unknown inventory also cannot establish that the jobs ended.
    first
        .events
        .send(Event::BackgroundJobs {
            snapshot: JobSnapshot::default(),
        })
        .unwrap();
    wait(&client, |s| {
        s.jobs.as_ref().is_some_and(|jobs| !jobs.available)
    })
    .await;
    assert_eq!(h.copies(), 0);
    first
        .events
        .send(Event::BackgroundJobs {
            snapshot: JobSnapshot {
                available: true,
                tasks: vec![],
            },
        })
        .unwrap();
    h.moved().await;
    assert_eq!(h.copies(), 1);
    client
        .send("e93bc7e3-5232-44d0-9d76-9a5efc78b7e5", "continue")
        .await
        .unwrap();
    let second = h.child().await;
    assert_eq!(first.key, A);
    assert_eq!(second.key, B);
    assert_eq!(second.resume.as_deref(), Some(CONVERSATION));
    // The turn ended with a job whose notice the move lost, so the chat is told to check it first.
    let lost_wake = h.input().await;
    assert!(lost_wake.text.contains("waiting on background commands"));
    ack(&second, &lost_wake);
    result(&second);
    let continued = h.input().await;
    assert_eq!(continued.text, "continue");
    ack(&second, &continued);
    second.events.send(usage(12.0)).unwrap();
    result(&second);
    wait(&client, |status| {
        !status.turn_active
            && status.dispatching == 0
            && status
                .account_usage
                .as_ref()
                .and_then(|usage| usage.weekly.as_ref())
                .is_some_and(|weekly| weekly.used_percent == 12.0)
    })
    .await;
    let reader = h.store.reader().unwrap();
    assert_eq!(
        reader
            .account_usage("claude", A)
            .unwrap()
            .unwrap()
            .weekly
            .unwrap()
            .used_percent,
        100.0
    );
    assert_eq!(
        reader
            .account_usage("claude", B)
            .unwrap()
            .unwrap()
            .weekly
            .unwrap()
            .used_percent,
        12.0
    );
    // Both snapshots and durable summaries expose the account change.
    let page =
        boblm_runner::events::cursor_page(&client, "s", boblm_protocol::client::Sequence(0), 256)
            .await
            .unwrap();
    assert_eq!(page.status.account_key.as_deref(), Some(B));
    let keys: Vec<_> = page
        .events
        .iter()
        .filter_map(|event| match event {
            boblm_protocol::client::StoredEvent::StateSummary { payload, .. } => {
                payload.account_key.as_deref()
            }
            _ => None,
        })
        .collect();
    let first_a = keys.iter().position(|key| *key == A).unwrap();
    let first_b = keys.iter().position(|key| *key == B).unwrap();
    assert!(first_a < first_b);
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn claude_handoff_waits_for_dispatch_acknowledgment_after_result() {
    let mut h = Harness::new(true);
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("11ba61cb-8507-46f8-a7f7-670b61ff3cba", "work")
        .await
        .unwrap();
    let child = h.child().await;
    let input = h.input().await;
    child.events.send(usage(100.0)).unwrap();
    result(&child);
    wait(&client, |s| !s.turn_active && s.dispatching == 1).await;
    assert_eq!(h.copies(), 0);
    child
        .events
        .send(Event::CommandLifecycle {
            command_uuid: input.uuid,
            state: LifecycleState::Completed,
        })
        .unwrap();
    h.moved().await;
    assert_eq!(h.copies(), 1);
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn claude_weekly_limit_failure_queues_one_automated_note_and_single_account_still_waits() {
    for enabled in [false, true] {
        let mut h = Harness::new(enabled);
        let runner = h.start().await;
        let client = runner.handle();
        client
            .send("b8f320d1-0f60-4c72-9751-791cc248df0f", "work")
            .await
            .unwrap();
        let first = h.child().await;
        let input = h.input().await;
        ack(&first, &input);
        first.events.send(Event::Assistant { message: serde_json::json!({"content":[{"type":"text","text":"Claude reported an error: Weekly limit reached. Usage resets tomorrow."}]}) }).unwrap();
        first
            .events
            .send(Event::Result {
                subtype: Some("error_during_execution".into()),
                is_error: Some(true),
            })
            .unwrap();
        if enabled {
            let second = h.child().await;
            let note = h.input().await;
            assert_eq!(second.key, B);
            assert_eq!(second.resume.as_deref(), Some(CONVERSATION));
            assert!(note.text.contains("last turn was cut off"));
            assert!(!note.human);
            assert_ne!(input.uuid, note.uuid);
            ack(&second, &note);
            result(&second);
            wait(&client, |s| !s.turn_active && s.dispatching == 0).await;
            assert_eq!(h.copies(), 1);
            assert!(h.inputs.try_recv().is_err());
            assert!(
                !h.store
                    .reader()
                    .unwrap()
                    .claude_account_needs_continuation("s")
                    .unwrap()
            );
        } else {
            wait(&client, |s| !s.turn_active && s.dispatching == 0).await;
            assert_eq!(h.copies(), 0);
            assert!(h.inputs.try_recv().is_err());
        }
        runner.shutdown().await.unwrap();
    }
}

/// Runs one turn on plan A that ends in a Claude error, with `reading` already reported as A's
/// weekly usage, and returns whether the chat stayed on A after settling.
async fn limit_failure_stays_on_a(reading: Option<f64>, error: &str) -> bool {
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("0a7e1c62-3f1f-4d06-9c70-5b83a7a8a6a1", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    if let Some(used) = reading {
        first.events.send(usage(used)).unwrap();
    }
    first.events.send(Event::Assistant { message: serde_json::json!({"content":[{"type":"text","text":format!("Claude reported an error: {error}")}]}) }).unwrap();
    first
        .events
        .send(Event::Result {
            subtype: Some("error_during_execution".into()),
            is_error: Some(true),
        })
        .unwrap();
    wait(&client, |s| !s.turn_active && s.dispatching == 0).await;
    // Give a switch every chance to happen before concluding that none will.
    for _ in 0..50 {
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let stayed = h.copies() == 0
        && h.children.try_recv().is_err()
        && h.store.reader().unwrap().sessions().unwrap()[0]
            .account_key
            .as_deref()
            == Some(A)
        && h.store
            .reader()
            .unwrap()
            .claude_account_exhaustions()
            .unwrap()
            .is_empty();
    runner.shutdown().await.unwrap();
    stayed
}

#[tokio::test]
async fn claude_chat_at_98_or_99_percent_weekly_does_not_switch() {
    for used in [98.0, 99.0, 99.9] {
        assert!(
            limit_failure_stays_on_a(Some(used), "You've hit your limit. Resets 7pm.").await,
            "{used}"
        );
    }
}

#[tokio::test]
async fn claude_five_hour_limit_never_marks_the_account_or_switches_below_100_percent() {
    // A recognized or unnamed five-hour failure never marks the account, whatever the weekly
    // reading says short of 100%.
    for (reading, error) in [
        (None, "5-hour usage limit reached. Resets 7pm."),
        (Some(99.0), "5-hour usage limit reached. Resets 7pm."),
        (Some(99.0), "5-hour limit reached. Resets 7pm."),
        (
            Some(99.0),
            "5-hour limit reached. Quota exceeded for this window.",
        ),
        (
            Some(99.0),
            "Overloaded. Weekly maintenance window in effect, retry later.",
        ),
        (Some(99.0), "You've hit your session limit. Resets 7pm."),
        (Some(99.0), "You've hit your limit. Resets 7pm."),
        (None, "You've hit your limit. Resets 7pm."),
        // A plan chat's billing phrase alone never marks the account either.
        (
            Some(99.0),
            "Your credit balance is too low to access the API.",
        ),
    ] {
        assert!(
            limit_failure_stays_on_a(reading, error).await,
            "{reading:?} {error}"
        );
    }
}

#[tokio::test]
async fn claude_five_hour_failure_does_not_stop_a_full_weekly_reading_from_moving_the_chat() {
    // The weekly reading at 100% is the weekly rule at work, not the five-hour failure: the
    // account has run out whichever window the message names, and no mark is recorded for it.
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("7b0f7e5a-1d52-4b43-8f3a-2c9d1e4a6b05", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    first.events.send(usage(100.0)).unwrap();
    first.events.send(Event::Assistant { message: serde_json::json!({"content":[{"type":"text","text":"Claude reported an error: 5-hour usage limit reached. Resets 7pm."}]}) }).unwrap();
    first
        .events
        .send(Event::Result {
            subtype: Some("error_during_execution".into()),
            is_error: Some(true),
        })
        .unwrap();
    h.moved().await;
    assert!(
        h.store
            .reader()
            .unwrap()
            .claude_account_exhaustions()
            .unwrap()
            .is_empty()
    );
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn claude_named_seven_day_limit_marks_the_account_and_switches() {
    // "7-day" names the weekly window although the generic limit phrases do not match it.
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("e1a3c9b7-6d0a-4c58-9b1e-4f2a8d3c7e60", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    first.events.send(Event::Assistant { message: serde_json::json!({"content":[{"type":"text","text":"Claude reported an error: You've hit your 7-day quota. Resets Nov 10."}]}) }).unwrap();
    first
        .events
        .send(Event::Result {
            subtype: Some("error_during_execution".into()),
            is_error: Some(true),
        })
        .unwrap();
    let second = h.child().await;
    let note = h.input().await;
    assert_eq!(second.key, B);
    assert!(note.text.contains("last turn was cut off"));
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn claude_unnamed_limit_with_a_full_weekly_reading_switches_and_queues_the_note() {
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("c1c0b1d0-86f5-4a63-8e0e-8b0b9b3c2f10", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    first.events.send(usage(100.0)).unwrap();
    first.events.send(Event::Assistant { message: serde_json::json!({"content":[{"type":"text","text":"Claude reported an error: You've hit your limit. Resets Nov 10."}]}) }).unwrap();
    first
        .events
        .send(Event::Result {
            subtype: Some("error_during_execution".into()),
            is_error: Some(true),
        })
        .unwrap();
    let second = h.child().await;
    let note = h.input().await;
    assert_eq!(second.key, B);
    assert!(note.text.contains("last turn was cut off"));
    assert_eq!(h.copies(), 1);
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn claude_idle_chat_switches_when_the_weekly_reading_reaches_100_percent() {
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("5d9f0e55-33f3-4c9c-9a14-0e3d7a6c8d7b", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    result(&first);
    wait(&client, |s| !s.turn_active && s.dispatching == 0).await;
    assert_eq!(h.copies(), 0);
    // The reading arrives while the chat is idle, as a passive usage poll would deliver it.
    first.events.send(usage(100.0)).unwrap();
    h.moved().await;
    assert_eq!(h.copies(), 1);
    assert!(
        !h.store
            .reader()
            .unwrap()
            .claude_account_needs_continuation("s")
            .unwrap(),
        "a chat that was not cut off gets no continuation note"
    );
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn claude_api_transient_rate_limit_does_not_exhaust_monthly_credit() {
    let mut h = Harness::new(false);
    h.store
        .set_claude_account_key("s", boblm_tuning::CLAUDE_ACCOUNT_KEY_API_B)
        .unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("631957fc-99a7-4f09-81eb-ab7316a61482", "review")
        .await
        .unwrap();
    let child = h.child().await;
    let input = h.input().await;
    ack(&child, &input);
    child.events.send(Event::Assistant { message: serde_json::json!({"content":[{"type":"text","text":"Claude reported an error: rate_limit_error: Too many requests, please retry shortly."}]}) }).unwrap();
    child
        .events
        .send(Event::Result {
            subtype: Some("error_during_execution".into()),
            is_error: Some(true),
        })
        .unwrap();
    wait(&client, |status| {
        !status.turn_active && status.dispatching == 0
    })
    .await;
    assert!(
        h.store
            .reader()
            .unwrap()
            .claude_account_exhaustions()
            .unwrap()
            .is_empty()
    );
    assert_eq!(h.copies(), 0);
    runner.shutdown().await.unwrap();
}

const WEEKLY: &str = "Claude reported an error: Weekly limit reached. Resets Nov 10.";

fn limit_error(child: &Child) {
    child
        .events
        .send(Event::Assistant {
            message: serde_json::json!({"content":[{"type":"text","text":WEEKLY}]}),
        })
        .unwrap();
}
fn error_result(child: &Child) {
    child
        .events
        .send(Event::Result {
            subtype: Some("error_during_execution".into()),
            is_error: Some(true),
        })
        .unwrap();
}

/// Starts a chat on A and returns it with its first child and the acknowledged input. The
/// test thread sends the child's events without awaiting, so the actor reads them as one batch
/// together with the child going away.
async fn started() -> (Harness, RunningSession, Child) {
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    runner
        .handle()
        .send("9a6d2f41-7c35-4e18-a0b2-5d8e3c1f7a64", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    (h, runner, first)
}
/// Gives a move every chance to happen before concluding that none will.
async fn settle(runner: &RunningSession) {
    for _ in 0..40 {
        runner.handle().status().await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
fn on_a(h: &Harness) -> bool {
    h.store.reader().unwrap().sessions().unwrap()[0]
        .account_key
        .as_deref()
        == Some(A)
}

#[tokio::test]
async fn a_held_chat_whose_child_ended_after_a_weekly_limit_switches_and_resumes() {
    let (mut h, runner, first) = started().await;
    limit_error(&first);
    error_result(&first);
    // The process goes away with the result, so the chat is held by the disconnect.
    drop(first);
    let second = h.child().await;
    let note = h.input().await;
    assert_eq!(second.key, B);
    assert_eq!(second.resume.as_deref(), Some(CONVERSATION));
    assert!(note.text.contains("last turn was cut off"));
    assert_eq!(h.copies(), 1);
    assert!(
        !runner.handle().status().await.unwrap().queue_held,
        "the move clears the hold"
    );
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_held_chat_with_unconfirmed_input_stays_where_it_is_after_a_weekly_limit() {
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    runner
        .handle()
        .send("a3c1e5d7-2b46-4f80-9d12-7e5a3c1b9f40", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let _unacknowledged = h.input().await;
    limit_error(&first);
    error_result(&first);
    drop(first);
    wait(&runner.handle(), |s| s.queue_held && s.uncertain == 1).await;
    settle(&runner).await;
    assert_eq!(h.copies(), 0);
    assert!(h.children.try_recv().is_err());
    assert!(on_a(&h));
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_dead_child_whose_newest_activity_is_the_limit_error_moves_without_a_result() {
    let (mut h, runner, first) = started().await;
    // The limit error ends the turn and the process goes away before any result: there is no
    // child to settle and no result that can come, so the quiet test is skipped.
    limit_error(&first);
    drop(first);
    let second = h.child().await;
    assert_eq!(second.key, B);
    assert!(h.input().await.text.contains("last turn was cut off"));
    assert_eq!(h.copies(), 1);
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_child_that_died_mid_turn_without_a_limit_error_stays_where_it_is() {
    let (mut h, runner, first) = started().await;
    first
        .events
        .send(Event::Assistant {
            message: serde_json::json!({"content":[{"type":"text","text":"working on it"}]}),
        })
        .unwrap();
    drop(first);
    wait(&runner.handle(), |s| s.queue_held && !s.running).await;
    // The account runs out afterwards, but the turn never ended.
    h.store
        .exhaust_claude_account("s", A, 4_000_000_000, true)
        .unwrap();
    settle(&runner).await;
    assert_eq!(h.copies(), 0);
    assert!(h.children.try_recv().is_err());
    assert!(on_a(&h));
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_resumed_chat_with_an_uncertain_message_never_moves() {
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    runner
        .handle()
        .send("b5d7f9a1-3c24-4e68-8a10-9d1f3b5c7e22", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let _unacknowledged = h.input().await;
    limit_error(&first);
    error_result(&first);
    drop(first);
    wait(&runner.handle(), |s| s.queue_held && s.uncertain == 1).await;
    // The owner resumes. The hold lifts, the message stays uncertain, and the account is out.
    runner.handle().resume().await.unwrap();
    settle(&runner).await;
    assert_eq!(runner.handle().status().await.unwrap().uncertain, 1);
    assert_eq!(h.copies(), 0);
    assert!(on_a(&h));
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_dead_child_that_had_background_jobs_stays_where_it_is() {
    let (mut h, runner, first) = started().await;
    first.events.send(jobs(1)).unwrap();
    limit_error(&first);
    error_result(&first);
    drop(first);
    wait(&runner.handle(), |s| s.queue_held && !s.running).await;
    settle(&runner).await;
    assert_eq!(h.copies(), 0, "its jobs are unknown, so the move waits");
    assert!(h.children.try_recv().is_err());
    assert!(on_a(&h));
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_hold_the_owner_made_by_archiving_is_never_cleared_by_a_move() {
    let (h, runner, first) = started().await;
    result(&first);
    wait(&runner.handle(), |s| !s.turn_active && s.dispatching == 0).await;
    runner.handle().archive(true).await.unwrap();
    runner.handle().archive(false).await.unwrap();
    wait(&runner.handle(), |s| s.queue_held && !s.running).await;
    // The account runs out while the chat sits reopened and held.
    h.store
        .exhaust_claude_account("s", A, 4_000_000_000, true)
        .unwrap();
    settle(&runner).await;
    assert_eq!(h.copies(), 0);
    assert!(on_a(&h));
    assert!(runner.handle().status().await.unwrap().queue_held);
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_turn_the_agent_started_by_itself_blocks_the_move_until_it_ends() {
    // Claude wakes itself when a job finishes; nothing marks that turn active. The jobs are
    // gone and the account is full, but the newest activity is not a result yet.
    let (mut h, runner, first) = started().await;
    first.events.send(jobs(1)).unwrap();
    first.events.send(usage(100.0)).unwrap();
    result(&first);
    wait(&runner.handle(), |s| {
        !s.turn_active && s.jobs.as_ref().is_some_and(|j| j.tasks.len() == 1)
    })
    .await;
    first.events.send(jobs(0)).unwrap();
    first.events.send(Event::Assistant { message: serde_json::json!({"content":[{"type":"text","text":"The job finished, checking."}]}) }).unwrap();
    wait(&runner.handle(), |s| {
        s.jobs.as_ref().is_some_and(|j| j.tasks.is_empty())
    })
    .await;
    settle(&runner).await;
    assert_eq!(h.copies(), 0, "the woken turn is still running");
    assert!(on_a(&h));
    result(&first);
    h.moved().await;
    assert_eq!(h.copies(), 1);
    assert!(
        tokio::time::timeout(Duration::from_millis(300), h.inputs.recv())
            .await
            .is_err(),
        "the woken turn ran, so no lost-wake note is queued"
    );
    runner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_failed_copy_holds_the_chat_and_is_not_retried_until_the_owner_resumes() {
    let mut h = Harness::new(true);
    h.factory.fail_copy.store(true, Ordering::SeqCst);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("4e8b0c7d-2f19-4a63-b5d8-1c6a9e3f7b20", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    limit_error(&first);
    error_result(&first);
    drop(first);
    wait(&client, |s| s.queue_held && s.held_reason.is_some()).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        h.factory.copy_attempts.load(Ordering::SeqCst),
        1,
        "a held chat does not retry a failed copy on its own"
    );
    assert_eq!(h.copies(), 0);
    runner.shutdown().await.unwrap();
}

fn jobs(count: usize) -> Event {
    Event::BackgroundJobs {
        snapshot: JobSnapshot {
            available: true,
            tasks: (0..count)
                .map(|n| BackgroundJob {
                    id: format!("job{n}"),
                    command: "bin/check".into(),
                    agent_key: None,
                })
                .collect(),
        },
    }
}

/// Runs a turn on A that ends while `outstanding` background jobs run, then finishes them with
/// the account at 100%. When `woken` is set, the job's completion notice starts a turn in the
/// old child before the move, as it does when the wake arrives first. Returns the note the move
/// queued, if any.
async fn moved_after_jobs(outstanding: usize, woken: bool) -> Option<String> {
    let mut h = Harness::new(true);
    h.store.set_claude_account_key("s", A).unwrap();
    let runner = h.start().await;
    let client = runner.handle();
    client
        .send("2f7a9d14-8b3c-4e60-a1d5-6c0b4e9f3a78", "work")
        .await
        .unwrap();
    let first = h.child().await;
    let input = h.input().await;
    ack(&first, &input);
    if outstanding > 0 {
        first.events.send(jobs(outstanding)).unwrap();
    }
    first.events.send(usage(100.0)).unwrap();
    result(&first);
    wait(&client, |s| {
        !s.turn_active
            && s.jobs
                .as_ref()
                .is_some_and(|j| j.tasks.len() == outstanding && (outstanding == 0 || j.available))
            || outstanding == 0 && !s.turn_active
    })
    .await;
    if outstanding > 0 {
        assert_eq!(h.copies(), 0, "running jobs block the move");
        if woken {
            // The notice wakes the chat: a turn starts, runs and ends with no jobs left.
            first.events.send(jobs(0)).unwrap();
            first.events.send(Event::Assistant { message: serde_json::json!({"content":[{"type":"text","text":"The job finished."}]}) }).unwrap();
            result(&first);
        } else {
            first.events.send(jobs(0)).unwrap();
        }
    }
    h.moved().await;
    // The handoff transaction queues the note in the commit that changes the account, so read
    // it from the store rather than racing the new child's spawn and dispatch under load.
    let note = h
        .store
        .reader()
        .unwrap()
        .messages("s", 0, i64::MAX)
        .unwrap()
        .into_iter()
        .find(|message| message.uuid != "2f7a9d14-8b3c-4e60-a1d5-6c0b4e9f3a78")
        .map(|message| message.content);
    runner.shutdown().await.unwrap();
    note
}

#[tokio::test]
async fn a_chat_moved_after_its_jobs_finished_but_before_the_wake_is_told_to_check_them() {
    let note = moved_after_jobs(1, false).await.expect("a note is queued");
    assert!(note.contains("waiting on background commands"), "{note}");
}

#[tokio::test]
async fn a_move_queues_no_job_note_without_outstanding_jobs_or_after_the_wake_ran() {
    assert!(moved_after_jobs(0, false).await.is_none());
    assert!(moved_after_jobs(1, true).await.is_none());
}
