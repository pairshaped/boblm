use boblm_store::{Error, PeerSpawn, Store};

const GLOBAL: usize = boblm_tuning::ARCHIVED_CHAT_LIMIT;
const PER_CHAT: usize = boblm_tuning::ARCHIVED_SUBAGENT_LIMIT_PER_CHAT;

fn store() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("limits.sqlite")).unwrap();
    (temp, store)
}
fn project(store: &Store) -> String {
    store.create_session("seed", "/fake", 1).unwrap();
    store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == "seed")
        .and_then(|session| session.project_id)
        .unwrap()
}
fn subagent(store: &Store, project: &str, root: &str, n: usize) -> String {
    let id = format!("10000000-0000-4000-8000-{n:012}");
    store
        .spawn_peer(PeerSpawn {
            request_id: id.clone(),
            caller: root.into(),
            arguments: format!(r#"{{"message":"work {id}"}}"#),
            project_id: project.into(),
            agent: "claude".into(),
            model: "sonnet".into(),
            effort: "high".into(),
            speed: None,
            title: "Fixture".into(),
            content: "work".into(),
            created_at: 2,
            parent_session_id: Some(root.into()),
            root_session_id: Some(root.into()),
            role: Some("implementer".into()),
            resolved: None,
            working_directory: None,
            account_key: None,
            throwaway: false,
            account_pinned: false,
        })
        .unwrap();
    id
}
fn archived(store: &Store) -> usize {
    store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .iter()
        .filter(|session| session.archived)
        .count()
}
fn refusal(result: Result<(), Error>) -> String {
    match result {
        Err(Error::ArchiveLimit(message)) => message,
        other => panic!("expected an archive-limit refusal, got {other:?}"),
    }
}

#[test]
fn a_root_keeps_at_most_the_per_chat_number_of_archived_subagents() {
    let (_temp, store) = store();
    let project = project(&store);
    store.create_session("root", "/fake", 1).unwrap();
    let children: Vec<_> = (0..=PER_CHAT)
        .map(|n| subagent(&store, &project, "root", n))
        .collect();
    for child in &children[..PER_CHAT] {
        store.set_archived(child, true).unwrap();
    }
    let message = refusal(store.set_archived(&children[PER_CHAT], true));
    assert!(
        message.contains("already has 5 archived subagents, and a chat may keep at most 5"),
        "{message}"
    );
    assert!(message.contains("delete this one instead of archiving it"));
    assert_eq!(
        archived(&store),
        PER_CHAT,
        "the refused archive changed nothing"
    );
    // Deleting an archived one makes room.
    store.delete_session(&children[0]).unwrap();
    store.set_archived(&children[PER_CHAT], true).unwrap();
    // Another root is unaffected, and archiving a root does not count against its own limit.
    store.create_session("other", "/fake", 1).unwrap();
    let theirs = subagent(&store, &project, "other", 100);
    store.set_archived(&theirs, true).unwrap();
    store.set_archived("other", true).unwrap();
}

#[test]
fn archiving_a_root_counts_its_whole_cascade_against_both_limits() {
    let (_temp, store) = store();
    let project = project(&store);
    store.create_session("big", "/fake", 1).unwrap();
    for n in 0..=PER_CHAT {
        subagent(&store, &project, "big", n);
    }
    let message = refusal(store.set_archived("big", true));
    assert!(
        message.contains("would leave it with 6 archived subagents"),
        "{message}"
    );
    assert_eq!(archived(&store), 0, "a refused cascade archives nothing");
    // Fill the global limit to two short, then a root with three subagents would need four.
    for n in 0..GLOBAL - 2 {
        let id = format!("filler-{n}");
        store.create_session(&id, "/fake", 1).unwrap();
        store.set_archived(&id, true).unwrap();
    }
    store.create_session("small", "/fake", 1).unwrap();
    for n in 200..203 {
        subagent(&store, &project, "small", n);
    }
    let message = refusal(store.set_archived("small", true));
    assert!(
        message.contains("already 98 archived chats") && message.contains("its 3 subagents"),
        "{message}"
    );
    assert_eq!(
        archived(&store),
        GLOBAL - 2,
        "the whole cascade was refused"
    );
}

#[test]
fn the_global_limit_counts_every_archived_chat_and_clears_when_one_is_deleted_or_reopened() {
    let (_temp, store) = store();
    let project = project(&store);
    for n in 0..GLOBAL {
        let id = format!("chat-{n}");
        store.create_session(&id, "/fake", 1).unwrap();
        store.set_archived(&id, true).unwrap();
    }
    store.create_session("one-more", "/fake", 1).unwrap();
    let message = refusal(store.set_archived("one-more", true));
    assert!(
        message.contains("already 100 archived chats, and at most 100 are kept"),
        "{message}"
    );
    assert!(message.contains("delete this chat instead of archiving it"));
    // A subagent counts too, though its own root has room.
    store.create_session("root", "/fake", 1).unwrap();
    let child = subagent(&store, &project, "root", 300);
    refusal(store.set_archived(&child, true));
    // Archiving what is already archived is never refused.
    store.set_archived("chat-0", true).unwrap();
    // Reopening and deleting both free a slot.
    store.set_archived("chat-0", false).unwrap();
    store.set_archived("one-more", true).unwrap();
    store.delete_session("chat-1").unwrap();
    store.set_archived(&child, true).unwrap();
}
