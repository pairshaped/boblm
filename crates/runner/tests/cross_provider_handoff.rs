use async_trait::async_trait;
use boblm_protocol::{Event, LifecycleState, Priority};
use boblm_runner::{Driver, DriverFactory, RunningSession};
use boblm_store::{HandoffDestination, Session, Store};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;

struct Input {
    id: String,
    text: String,
    priority: Option<Priority>,
}

struct Child {
    session: String,
    events: mpsc::UnboundedSender<Event>,
    inputs: mpsc::UnboundedReceiver<Input>,
}

impl Child {
    async fn input(&mut self) -> Input {
        tokio::time::timeout(Duration::from_secs(4), self.inputs.recv())
            .await
            .unwrap()
            .unwrap()
    }

    fn ack(&self, input: &Input, state: LifecycleState) {
        self.events
            .send(Event::CommandLifecycle {
                command_uuid: input.id.clone(),
                state,
            })
            .unwrap();
    }

    fn result(&self) {
        self.events
            .send(Event::Result {
                subtype: Some("success".into()),
                is_error: Some(false),
            })
            .unwrap();
    }
}

struct Fake {
    events: mpsc::UnboundedReceiver<Event>,
    inputs: mpsc::UnboundedSender<Input>,
}

#[async_trait]
impl Driver for Fake {
    async fn send(
        &mut self,
        uuid: &str,
        content: &str,
        priority: Option<Priority>,
    ) -> io::Result<()> {
        self.inputs
            .send(Input {
                id: uuid.into(),
                text: content.into(),
                priority,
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
        Ok(())
    }
}

struct Factory {
    draining: AtomicBool,
    children: mpsc::UnboundedSender<Child>,
}

#[async_trait]
impl DriverFactory for Factory {
    async fn cross_handoff_destination(
        &self,
        _: &Store,
        session: &Session,
        _active: bool,
    ) -> io::Result<Option<HandoffDestination>> {
        Ok(
            (self.draining.load(Ordering::Relaxed) && session.agent == "claude").then(|| {
                HandoffDestination {
                    source_reset: i64::MAX,
                    agent: "codex".into(),
                    model: boblm_tuning::MODEL_GPT_6_3_ASTRA.into(),
                    effort: Some("high".into()),
                    account_key: boblm_tuning::CODEX_ACCOUNT_KEY_PLAN.into(),
                }
            }),
        )
    }

    async fn spawn(&self, session: &Session) -> io::Result<Box<dyn Driver>> {
        let (events, events_rx) = mpsc::unbounded_channel();
        let (inputs, inputs_rx) = mpsc::unbounded_channel();
        self.children
            .send(Child {
                session: session.id.clone(),
                events,
                inputs: inputs_rx,
            })
            .map_err(io::Error::other)?;
        Ok(Box::new(Fake {
            events: events_rx,
            inputs,
        }))
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    store: Store,
    factory: Arc<Factory>,
    children: mpsc::UnboundedReceiver<Child>,
}

fn message_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Harness {
    fn new(draining: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("handoffs.db")).unwrap();
        store.create_session("source", "/", 1).unwrap();
        let (tx, children) = mpsc::unbounded_channel();
        Self {
            _dir: dir,
            store,
            factory: Arc::new(Factory {
                draining: AtomicBool::new(draining),
                children: tx,
            }),
            children,
        }
    }

    async fn start(&self, id: &str) -> RunningSession {
        RunningSession::start(self.store.clone(), id, self.factory.clone())
            .await
            .unwrap()
    }

    async fn child(&mut self, id: &str) -> Child {
        let child = tokio::time::timeout(Duration::from_secs(4), self.children.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(child.session, id);
        child
    }

    fn archived(&self, id: &str) -> bool {
        self.store
            .reader()
            .unwrap()
            .sessions()
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
            .unwrap()
            .archived
    }
}

#[tokio::test]
async fn cross_provider_handoff_idle_chat_holds_input_and_waits_for_completion_to_archive() {
    let mut h = Harness::new(true);
    let source = h.start("source").await;
    let handle = source.handle();
    handle.status().await.unwrap();
    assert!(h.children.try_recv().is_err());

    let first = message_id();
    handle
        .send(&first, "the first inbound message")
        .await
        .unwrap();
    let mut child = h.child("source").await;
    let instruction = child.input().await;
    assert!(instruction.text.contains("call hand_off"));
    assert!(instruction.priority.is_none());
    child.ack(&instruction, LifecycleState::Started);
    let second = message_id();
    handle
        .send_from_peer(&second, "a peer speaks during handoff", "peer")
        .await
        .unwrap();
    assert!(child.inputs.try_recv().is_err());

    let replacement = handle
        .finish_handoff("Current state and the next step.".into(), None)
        .await
        .unwrap();
    assert_eq!(
        handle
            .finish_handoff("Duplicate".into(), None)
            .await
            .unwrap(),
        replacement
    );
    assert!(
        matches!(handle.send(&message_id(), "racing late message").await,
        Err(boblm_runner::Error::Store(boblm_store::Error::ChatMoved(id))) if id == replacement)
    );
    let destination = h.start(&replacement).await;
    let mut child = h.child(&replacement).await;
    let summary = child.input().await;
    assert!(summary.text.contains("Current state and the next step."));
    assert!(summary.text.contains("(source)"));
    child.ack(&summary, LifecycleState::Started);
    child.result();
    assert!(!h.archived("source"));
    assert!(child.inputs.try_recv().is_err());
    child.ack(&summary, LifecycleState::Completed);
    assert_eq!(child.input().await.id, first);
    assert_eq!(child.input().await.id, second);
    assert!(h.archived("source"));
    destination.shutdown().await.unwrap();
    source.shutdown().await.unwrap();
}

#[tokio::test]
async fn cross_provider_handoff_busy_chat_steers_and_moves_a_write_without_an_ack() {
    let mut h = Harness::new(false);
    let source = h.start("source").await;
    let handle = source.handle();
    let original = message_id();
    handle.send(&original, "working request").await.unwrap();
    let mut child = h.child("source").await;
    let input = child.input().await;
    child.ack(&input, LifecycleState::Started);
    let unacknowledged = message_id();
    handle
        .send(&unacknowledged, "written without acknowledgment")
        .await
        .unwrap();
    assert_eq!(child.input().await.id, unacknowledged);
    h.factory.draining.store(true, Ordering::Relaxed);
    child
        .events
        .send(Event::Usage {
            five_hour: None,
            weekly: None,
            credits: None,
            context: None,
        })
        .unwrap();
    let instruction = child.input().await;
    assert_eq!(instruction.priority, Some(Priority::Next));
    child.ack(&instruction, LifecycleState::Started);
    let replacement = handle
        .finish_handoff("Carry on with the work.".into(), None)
        .await
        .unwrap();
    let reader = h.store.reader().unwrap();
    assert_eq!(
        reader.message(&original).unwrap().unwrap().session,
        "source"
    );
    let moved = reader.message(&unacknowledged).unwrap().unwrap();
    assert_eq!(moved.session, replacement);
    assert_eq!(moved.delivery_state, "queued");
    source.shutdown().await.unwrap();
}

#[tokio::test]
async fn cross_provider_handoff_recovers_an_instruction_after_runner_restart() {
    let mut h = Harness::new(true);
    let source = h.start("source").await;
    let held = message_id();
    source.handle().send(&held, "owner input").await.unwrap();
    let mut child = h.child("source").await;
    let before = child.input().await;
    source.shutdown().await.unwrap();

    let restarted = h.start("source").await;
    let mut child = h.child("source").await;
    let after = child.input().await;
    assert_eq!(after.id, before.id);
    child.ack(&after, LifecycleState::Started);
    let target = restarted
        .handle()
        .finish_handoff("Summary after restart.".into(), None)
        .await
        .unwrap();
    assert_eq!(
        h.store
            .reader()
            .unwrap()
            .message(&held)
            .unwrap()
            .unwrap()
            .session,
        target
    );
    restarted.shutdown().await.unwrap();
}

#[tokio::test]
async fn cross_provider_handoff_gives_one_reminder_then_releases_inbound_messages() {
    let mut h = Harness::new(true);
    let source = h.start("source").await;
    let handle = source.handle();
    let held = message_id();
    handle.send(&held, "please deliver this").await.unwrap();
    let mut child = h.child("source").await;
    let first = child.input().await;
    child.ack(&first, LifecycleState::Started);
    child.result();
    let reminder = child.input().await;
    assert_ne!(reminder.id, first.id);
    assert_eq!(first.text, reminder.text);
    child.ack(&reminder, LifecycleState::Started);
    child.result();
    assert_eq!(child.input().await.id, held);
    let reader = h.store.reader().unwrap();
    assert_eq!(reader.delivery_target("source").unwrap(), "source");
    let events = reader.events_since("source", 0, 100).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "handoff_error")
            .count(),
        1
    );
    source.shutdown().await.unwrap();
}

#[tokio::test]
async fn cross_provider_handoff_leaves_archived_chats_asleep_until_owner_input_reopens_them() {
    let mut h = Harness::new(true);
    h.store.set_archived("source", true).unwrap();
    let source = h.start("source").await;
    let handle = source.handle();
    assert!(handle.status().await.unwrap().archived);
    assert!(
        handle
            .send_from_peer(&message_id(), "cannot reopen", "peer")
            .await
            .is_err()
    );
    assert!(h.children.try_recv().is_err());
    handle
        .send(&message_id(), "reopen this chat")
        .await
        .unwrap();
    let mut child = h.child("source").await;
    assert!(child.input().await.text.contains("call hand_off"));
    source.shutdown().await.unwrap();
}

#[tokio::test]
async fn cross_provider_handoff_requires_an_available_empty_job_inventory() {
    let mut h = Harness::new(true);
    let source = h.start("source").await;
    let handle = source.handle();
    handle.send(&message_id(), "work").await.unwrap();
    let mut child = h.child("source").await;
    let instruction = child.input().await;
    child.ack(&instruction, LifecycleState::Started);
    for (available, tasks) in [
        (false, Vec::new()),
        (
            true,
            vec![boblm_protocol::jobs::BackgroundJob {
                id: "job".into(),
                command: "cargo check".into(),
                agent_key: None,
            }],
        ),
    ] {
        child
            .events
            .send(Event::BackgroundJobs {
                snapshot: boblm_protocol::jobs::JobSnapshot { available, tasks },
            })
            .unwrap();
        let err = handle
            .finish_handoff("Summary".into(), None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("background jobs"));
    }
    child
        .events
        .send(Event::BackgroundJobs {
            snapshot: boblm_protocol::jobs::JobSnapshot {
                available: true,
                tasks: Vec::new(),
            },
        })
        .unwrap();
    assert!(handle.finish_handoff("Summary".into(), None).await.is_ok());
    source.shutdown().await.unwrap();
}
