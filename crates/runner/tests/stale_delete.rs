//! A deletion that stops the agent and then does not happen must leave the chat as it was
//! (ADR 0057), and a stale deletion must not stop a chat that has input.
use async_trait::async_trait;
use boblm_protocol::{Event, LifecycleState, Priority};
use boblm_runner::{Driver, DriverFactory, RunningSession};
use boblm_store::{NewSecretRequest, Session, Store};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;

const SOME: &str = "00000000-0000-4000-8000-000000000001";
const OTHER: &str = "00000000-0000-4000-8000-000000000002";
const LATE: i64 = i64::MAX / 2;

struct Fake {
    inputs: mpsc::UnboundedSender<String>,
    shutdowns: Arc<AtomicUsize>,
    events: mpsc::UnboundedReceiver<Event>,
}
#[async_trait]
impl Driver for Fake {
    async fn send(&mut self, _: &str, content: &str, _: Option<Priority>) -> io::Result<()> {
        self.inputs.send(content.into()).map_err(io::Error::other)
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
        self.shutdowns.fetch_add(1, Ordering::SeqCst);
        self.events.close();
        Ok(())
    }
}
struct Factory {
    inputs: mpsc::UnboundedSender<String>,
    shutdowns: Arc<AtomicUsize>,
    spawns: Arc<AtomicUsize>,
    // Kept open so the fake child stays connected and says nothing.
    quiet: Arc<std::sync::Mutex<Vec<mpsc::UnboundedSender<Event>>>>,
}
#[async_trait]
impl DriverFactory for Factory {
    async fn spawn(&self, _: &Session) -> io::Result<Box<dyn Driver>> {
        self.spawns.fetch_add(1, Ordering::SeqCst);
        let (events, receiver) = mpsc::unbounded_channel();
        self.quiet.lock().unwrap().push(events);
        Ok(Box::new(Fake {
            inputs: self.inputs.clone(),
            shutdowns: self.shutdowns.clone(),
            events: receiver,
        }))
    }
}
struct Harness {
    _temp: tempfile::TempDir,
    store: Store,
    runner: RunningSession,
    inputs: mpsc::UnboundedReceiver<String>,
    shutdowns: Arc<AtomicUsize>,
    spawns: Arc<AtomicUsize>,
    quiet: Arc<std::sync::Mutex<Vec<mpsc::UnboundedSender<Event>>>>,
}
async fn harness() -> Harness {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("stale-delete.sqlite")).unwrap();
    store.create_session("s", "/tmp", 1).unwrap();
    let (inputs_tx, inputs) = mpsc::unbounded_channel();
    let (shutdowns, spawns) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let quiet = Arc::new(std::sync::Mutex::new(Vec::new()));
    let factory = Arc::new(Factory {
        inputs: inputs_tx,
        shutdowns: shutdowns.clone(),
        spawns: spawns.clone(),
        quiet: quiet.clone(),
    });
    let runner = RunningSession::start(store.clone(), "s", factory)
        .await
        .unwrap();
    Harness {
        _temp: temp,
        store,
        runner,
        inputs,
        shutdowns,
        spawns,
        quiet,
    }
}
async fn delivered(h: &mut Harness) -> String {
    tokio::time::timeout(Duration::from_secs(30), h.inputs.recv())
        .await
        .expect("the message should reach the agent")
        .unwrap()
}

/// One finished turn, so the agent is connected and idle and the queue is not held.
async fn finish_one_turn(h: &mut Harness) {
    let handle = h.runner.handle();
    assert!(handle.send_from_peer(SOME, "first", "peer").await.unwrap());
    assert_eq!(delivered(h).await, "first");
    let events = h.quiet.lock().unwrap()[0].clone();
    events
        .send(Event::CommandLifecycle {
            command_uuid: SOME.into(),
            state: LifecycleState::Started,
        })
        .unwrap();
    events
        .send(Event::CommandLifecycle {
            command_uuid: SOME.into(),
            state: LifecycleState::Completed,
        })
        .unwrap();
    events
        .send(Event::Result {
            subtype: Some("success".into()),
            is_error: Some(false),
        })
        .unwrap();
    let idle = async {
        loop {
            let status = handle.status().await.unwrap();
            if !status.turn_active && status.dispatching == 0 && status.queued == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), idle)
        .await
        .unwrap();
    assert!(!handle.status().await.unwrap().queue_held);
}

#[tokio::test]
async fn a_stale_delete_refuses_a_chat_with_input_and_stops_nothing() {
    let mut h = harness().await;
    let handle = h.runner.handle();
    // The message is accepted first, so the runner knows of it when the delete command arrives.
    assert!(handle.send_from_peer(SOME, "work", "peer").await.unwrap());
    assert!(!handle.prepare_delete_if_stale(LATE).await.unwrap());
    assert_eq!(h.shutdowns.load(Ordering::SeqCst), 0, "nothing was stopped");
    assert_eq!(
        delivered(&mut h).await,
        "work",
        "the accepted input is delivered"
    );
}

#[tokio::test]
async fn cancelling_a_prepared_stale_delete_restores_delivery_of_input() {
    let mut h = harness().await;
    let handle = h.runner.handle();
    finish_one_turn(&mut h).await;
    assert!(
        handle.prepare_delete_if_stale(LATE).await.unwrap(),
        "idle and stale"
    );
    assert_eq!(
        h.shutdowns.load(Ordering::SeqCst),
        1,
        "the agent was stopped"
    );
    // Anything sent while the chat is prepared is refused, not accepted and lost.
    assert!(
        handle
            .send_from_peer(OTHER, "too early", "peer")
            .await
            .is_err()
    );
    assert!(
        handle.status().await.unwrap().queue_held,
        "stopping the agent for the deletion holds the queue"
    );
    handle.cancel_prepared_deletion().await.unwrap();
    assert!(
        !handle.status().await.unwrap().queue_held,
        "the cancel lifts the hold the deletion put there"
    );
    assert!(
        handle
            .send_from_peer(OTHER, "after the cancel", "peer")
            .await
            .unwrap()
    );
    assert_eq!(delivered(&mut h).await, "after the cancel");
    assert_eq!(
        h.spawns.load(Ordering::SeqCst),
        2,
        "the agent started again for it"
    );
}

#[tokio::test]
async fn a_stale_delete_refuses_a_chat_with_recent_activity() {
    let h = harness().await;
    assert!(
        !h.runner.handle().prepare_delete_if_stale(0).await.unwrap(),
        "activity after the cutoff"
    );
    assert_eq!(h.shutdowns.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_delete_the_store_refuses_leaves_the_chat_taking_input() {
    let mut h = harness().await;
    // A credential being saved refuses deletion, in the store's transaction.
    let keys = ["TOKEN".to_owned()];
    h.store
        .create_secret_request(
            NewSecretRequest {
                id: "20000000-0000-4000-8000-000000000001",
                session: "s",
                file: "/tmp/credential",
                key: &keys,
                expires_at: i64::MAX / 4,
                created_at: 1,
            },
            4,
        )
        .unwrap();
    assert!(matches!(
        h.store
            .claim_secret_request("20000000-0000-4000-8000-000000000001", 2)
            .unwrap(),
        boblm_store::SecretClaim::Claimed(_)
    ));
    finish_one_turn(&mut h).await;
    let handle = h.runner.handle();
    assert!(handle.delete().await.is_err(), "the deletion is refused");
    assert!(
        !handle.status().await.unwrap().queue_held,
        "a refused deletion does not leave the queue held"
    );
    assert!(
        handle
            .send_from_peer(OTHER, "still here", "peer")
            .await
            .unwrap()
    );
    assert_eq!(delivered(&mut h).await, "still here");
}

#[tokio::test]
async fn cancelling_a_deletion_that_made_input_uncertain_says_why_the_queue_stays_held() {
    let mut h = harness().await;
    let handle = h.runner.handle();
    // The agent has the message but has not acknowledged it, so stopping it makes it uncertain.
    assert!(
        handle
            .send_from_peer(SOME, "in flight", "peer")
            .await
            .unwrap()
    );
    assert_eq!(delivered(&mut h).await, "in flight");
    handle.prepare_delete().await.unwrap();
    handle.cancel_prepared_deletion().await.unwrap();
    let status = handle.status().await.unwrap();
    assert!(
        status.queue_held,
        "unconfirmed input is never sent again on its own"
    );
    let reason = status.held_reason.expect("the owner is told why");
    assert!(reason.contains("deletion"), "{reason}");
    assert!(reason.contains("Resume"), "{reason}");
}
