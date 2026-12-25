//! Claude account credentials, routing and config isolation (ADR 0047).
use boblm_tuning::{claude_accounts::PlanAccount, *};
use std::{
    io,
    path::{Path, PathBuf},
};
use tokio::process::Command;

/// Enabled Claude accounts for one server instance.
#[derive(Clone, Copy)]
pub struct EnabledAccounts {
    pub plan: &'static [&'static str],
    pub api: &'static [&'static str],
}

impl Default for EnabledAccounts {
    fn default() -> Self {
        Self {
            plan: CLAUDE_PLAN_ACCOUNTS,
            api: CLAUDE_API_ACCOUNTS,
        }
    }
}

pub fn is_api(key: &str) -> bool {
    matches!(key, CLAUDE_ACCOUNT_KEY_API_A | CLAUDE_ACCOUNT_KEY_API_B)
}

pub fn home(data_dir: &Path, key: &str) -> io::Result<PathBuf> {
    let (_, path) = CLAUDE_ACCOUNT_HOMES.iter().find(|(candidate, _)| *candidate == key)
        .ok_or_else(|| io::Error::other(format!("The Claude account key {key:?} has no configured home. Check CLAUDE_ACCOUNT_HOMES in crates/tuning.")))?;
    if path.is_empty() {
        return std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".claude")))
            .ok_or_else(|| io::Error::other("Claude has no default config folder because HOME is missing. Set HOME and restart BobLM."));
    }
    Ok(data_dir.join(path))
}

pub fn account_id(data_dir: &Path, key: &str) -> Option<String> {
    if is_api(key) {
        return Some(key.into());
    }
    if key == CLAUDE_ACCOUNT_KEY_PLAN_A {
        return boblm_claude_driver::account::account_id();
    }
    boblm_claude_driver::account::account_id_in(&home(data_dir, key).ok()?.join(".claude.json"))
}

pub async fn api_key(account: &str) -> Result<String, String> {
    let (path, label, setting) = match account {
        CLAUDE_ACCOUNT_KEY_API_A => (
            CLAUDE_API_SOPS_KEY_A,
            "the Claude API key for account A",
            "CLAUDE_API_SOPS_KEY_A in crates/tuning",
        ),
        CLAUDE_ACCOUNT_KEY_API_B => (
            CLAUDE_API_SOPS_KEY_B,
            "the Claude API key for account B",
            "CLAUDE_API_SOPS_KEY_B in crates/tuning",
        ),
        _ => {
            return Err(
                "This Claude account is not an API account. Check the account key in tuning."
                    .into(),
            );
        }
    };
    let key = path.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
    crate::secrets::read_secret_labeled(CLAUDE_API_SOPS_FILE, &key, Path::new("/"), label, setting)
        .await
}

/// The provider's own account ID for a plan key, else the last one a chat of that key launched with.
pub fn plan_account_id(reader: &boblm_store::Reader, data_dir: &Path, key: &str) -> Option<String> {
    account_id(data_dir, key).or_else(|| {
        reader
            .sessions()
            .ok()?
            .into_iter()
            .find(|session| {
                session.agent == "claude"
                    && session
                        .account_key
                        .as_deref()
                        .unwrap_or(CLAUDE_ACCOUNT_KEY_PLAN_A)
                        == key
                    && session.account_id.as_deref().is_some_and(|id| !is_api(id))
            })
            .and_then(|session| session.account_id)
    })
}

/// Attribute each sample to the UUID from that account's own config, never another chat.
pub fn plan_accounts(
    store: &boblm_store::Store,
    enabled: &[&'static str],
) -> Result<Vec<PlanAccount>, String> {
    let reader = store.reader().map_err(|error| error.to_string())?;
    let data_dir = store.path().parent().unwrap_or(Path::new("."));
    let marks = reader
        .claude_account_exhaustions()
        .map_err(|error| error.to_string())?;
    let mut accounts = Vec::new();
    for &key in enabled {
        let id = plan_account_id(&reader, data_dir, key);
        let usage = id
            .map(|id| reader.account_usage("claude", &id))
            .transpose()
            .map_err(|error| error.to_string())?
            .flatten();
        accounts.push(PlanAccount {
            key,
            used_percent: usage
                .as_ref()
                .and_then(|usage| usage.weekly.as_ref())
                .map(|reading| reading.used_percent),
            resets_at: usage
                .as_ref()
                .and_then(|usage| usage.weekly.as_ref())
                .and_then(|reading| reading.resets_at),
            exhausted_until: marks
                .iter()
                .find(|(candidate, _)| candidate == key)
                .map(|(_, until)| *until),
        });
    }
    Ok(accounts)
}

/// The weekly reset before which a chat may not return to `source`, or one weekly window
/// from now when that reset is unknown or already past.
fn source_reset(source: &PlanAccount, now: i64) -> i64 {
    source
        .resets_at
        .filter(|reset| *reset > now)
        .unwrap_or_else(|| {
            now.saturating_add(i64::try_from(WEEKLY_USAGE_WINDOW_MINUTES * 60).unwrap_or(i64::MAX))
        })
}

/// The plain name for a plan key, as the owner and the move reply say it.
pub fn plan_label(key: &str) -> String {
    match key {
        CLAUDE_ACCOUNT_KEY_PLAN_A => "Claude plan A".into(),
        CLAUDE_ACCOUNT_KEY_PLAN_B => "Claude plan B".into(),
        other => format!("the Claude account {other}"),
    }
}

/// The handoff the owner asked for. The account's own usage never matters here: the owner
/// chose the destination, and the source is excluded until its weekly reset like any handoff.
pub fn manual_handoff(
    store: &boblm_store::Store,
    source: &str,
    target: &str,
    target_account_id: Option<String>,
    enabled: &[&'static str],
    now: i64,
) -> Result<boblm_runner::ClaudeHandoff, String> {
    let accounts = plan_accounts(store, enabled)?;
    let source_reset = accounts
        .iter()
        .find(|account| account.key == source)
        .map_or_else(
            || {
                now.saturating_add(
                    i64::try_from(WEEKLY_USAGE_WINDOW_MINUTES * 60).unwrap_or(i64::MAX),
                )
            },
            |account| source_reset(account, now),
        );
    Ok(boblm_runner::ClaudeHandoff {
        source: source.into(),
        target: target.into(),
        account_id: target_account_id,
        source_reset,
    })
}

pub fn handoff_target(
    store: &boblm_store::Store,
    session: &boblm_store::Session,
    enabled: &[&'static str],
    now: i64,
) -> Result<Option<boblm_runner::ClaudeHandoff>, String> {
    if enabled.len() < 2 {
        return Ok(None);
    }
    // A chat started on an explicit account stays there (ADR 0058).
    if store
        .reader()
        .and_then(|reader| reader.is_account_pinned(&session.id))
        .map_err(|error| error.to_string())?
    {
        return Ok(None);
    }
    let key = session
        .account_key
        .as_deref()
        .unwrap_or(CLAUDE_ACCOUNT_KEY_PLAN_A);
    if is_api(key) {
        return Ok(None);
    }
    let accounts = plan_accounts(store, enabled)?;
    let Some(source) = accounts.iter().find(|account| account.key == key) else {
        return Ok(None);
    };
    let source_reset = source_reset(source, now);
    let visits = store
        .reader()
        .map_err(|error| error.to_string())?
        .claude_account_handoffs(&session.id)
        .map_err(|error| error.to_string())?;
    let excluded: Vec<&str> = visits
        .iter()
        .filter(|(_, until)| *until > now)
        .map(|(key, _)| key.as_str())
        .collect();
    // Only an account that has actually run out moves a running chat; the routing cutoff
    // that keeps new chats away does not.
    let Some(target) = claude_accounts::switch_target(&accounts, key, &excluded, now) else {
        return Ok(None);
    };
    let data = store.path().parent().unwrap_or(Path::new("."));
    Ok(Some(boblm_runner::ClaudeHandoff {
        source: key.into(),
        target: target.key.into(),
        account_id: account_id(data, target.key),
        source_reset,
    }))
}

pub fn choose_plan(
    store: &boblm_store::Store,
    enabled: &[&'static str],
    now: i64,
) -> Result<&'static str, String> {
    if let [key] = enabled {
        return Ok(key);
    }
    let accounts = plan_accounts(store, enabled)?;
    claude_accounts::choose_for_owner(&accounts, now).map(|account| account.key)
        .ok_or_else(|| "No Claude plan accounts are enabled. Add an account to CLAUDE_PLAN_ACCOUNTS in crates/tuning and rebuild BobLM.".into())
}

/// Explicit model spawns retain their allowance fallback after excluding full accounts.
pub fn choose_plan_for_spawn(
    store: &boblm_store::Store,
    enabled: &[&'static str],
    now: i64,
) -> Result<&'static str, String> {
    let counts = store
        .reader()
        .map_err(|error| error.to_string())?
        .open_provider_counts()
        .map_err(|error| error.to_string())?;
    let accounts = plan_accounts(store, enabled)?;
    let mut reasons = Vec::new();
    let candidates: Vec<_> = accounts
        .into_iter()
        .filter(|account| {
            let reason = provider_group("claude", MODEL_SONNET, Some(account.key))
                .and_then(|group| counts.spawn_rejection(group, false));
            if let Some(reason) = reason {
                reasons.push(reason);
                false
            } else {
                true
            }
        })
        .collect();
    claude_accounts::choose_for_owner(&candidates, now).map(|account| account.key).ok_or_else(|| {
        if reasons.is_empty() { "No Claude plan account has available allowance and an open slot. Wait for an allowance reset or archive a finished chat before spawning another.".into() } else { reasons.join(" ") }
    })
}

pub fn choose_api_from(
    store: &boblm_store::Store,
    enabled: &[&'static str],
    now: i64,
) -> Result<Option<&'static str>, String> {
    let reader = store.reader().map_err(|error| error.to_string())?;
    let counts = reader
        .open_provider_counts()
        .map_err(|error| error.to_string())?;
    let marks = reader
        .claude_account_exhaustions()
        .map_err(|error| error.to_string())?;
    let legacy = reader
        .role_exhaustions()
        .map_err(|error| error.to_string())?
        .iter()
        .any(|mark| mark.step == StepId::ReviewerClaudeApi && mark.until > now);
    for &key in enabled {
        if provider_group("claude", MODEL_HAIKU, Some(key))
            .is_some_and(|group| counts.spawn_rejection(group, true).is_some())
        {
            continue;
        }

        if key == CLAUDE_ACCOUNT_KEY_API_A && legacy {
            continue;
        }
        if api_has_credit(&reader, &marks, key, now)? {
            return Ok(Some(key));
        }
    }
    Ok(None)
}

/// Whether an API account may spend credit now: no unexpired quota or billing mark and no
/// recorded empty balance. An unknown balance counts as credit.
pub fn api_has_credit(
    reader: &boblm_store::Reader,
    marks: &[(String, i64)],
    key: &str,
    now: i64,
) -> Result<bool, String> {
    if marks
        .iter()
        .any(|(candidate, until)| candidate == key && *until > now)
    {
        return Ok(false);
    }
    let usage = reader
        .account_usage("claude", key)
        .map_err(|error| error.to_string())?;
    Ok(!usage
        .as_ref()
        .and_then(|usage| usage.credits.as_ref())
        .is_some_and(|reading| reading.balance.is_some_and(|balance| balance <= 0.0)))
}

/// Haiku reviewers on the Claude API or a Claude plan compact early (ADR 0051). No other
/// launch gets the window, even when it runs Haiku.
pub fn configure_reviewer_compaction(
    command: &mut Command,
    role: Option<&str>,
    agent: &str,
    model: &str,
) {
    command.env_remove("CLAUDE_CODE_AUTO_COMPACT_WINDOW");
    if role == Some("reviewer") && agent == "claude" && model == boblm_tuning::MODEL_HAIKU {
        command.env(
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
            boblm_tuning::CLAUDE_REVIEWER_AUTO_COMPACT_WINDOW_TOKENS.to_string(),
        );
    }
}

/// Only API children receive a key. Subscription children cannot inherit API authentication.
pub fn configure(
    command: &mut Command,
    data_dir: &Path,
    account_key: Option<&str>,
    api_key: Option<String>,
) -> io::Result<()> {
    for name in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
    ] {
        command.env_remove(name);
    }
    let key = account_key.unwrap_or(CLAUDE_ACCOUNT_KEY_PLAN_A);
    // Plan A preserves the existing default-config lookup, including ~/.claude.json.
    if key == CLAUDE_ACCOUNT_KEY_PLAN_A {
        return Ok(());
    }
    let home = home(data_dir, key)?;
    private_dir(&home)?;
    command.env("CLAUDE_CONFIG_DIR", home);
    if !is_api(key) {
        return Ok(());
    }
    let api_key = api_key.ok_or_else(|| io::Error::other(format!("The Claude API account {key} has no API key. Save its key in the configured SOPS file and try again.")))?;
    for name in [
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
    ] {
        command.env_remove(name);
    }
    command.env("ANTHROPIC_API_KEY", api_key);
    Ok(())
}

/// Copy a Claude chat's transcript from its own account home to another account's home.
pub fn copy_session_transcript(
    data_dir: &Path,
    session: &boblm_store::Session,
    target: &str,
) -> io::Result<()> {
    let Some(conversation) = session.agent_session_id.as_deref() else {
        return Ok(());
    };
    let source = home(
        data_dir,
        session
            .account_key
            .as_deref()
            .unwrap_or(CLAUDE_ACCOUNT_KEY_PLAN_A),
    )?;
    copy_transcript(&source, &home(data_dir, target)?, conversation)
}

fn private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

/// Copy just this conversation's transcript and its companion directory (subagents, etc.).
/// Preserve project folder names, including conversations that changed working directory.
pub fn copy_transcript(source: &Path, target: &Path, conversation: &str) -> io::Result<()> {
    let id = uuid::Uuid::parse_str(conversation).map_err(|error| io::Error::other(format!("The Claude conversation ID cannot be copied: {error}. Restore its valid session ID before resuming.")))?.to_string();
    if id != conversation {
        return Err(io::Error::other(
            "The Claude conversation ID is not canonical. Restore its original session ID before resuming.",
        ));
    }
    if source == target {
        return Err(io::Error::other(
            "Both Claude accounts use the same config folder. Give each account its own home before handing off.",
        ));
    }
    let mut copied = false;
    for entry in std::fs::read_dir(source.join("projects"))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let transcript = entry.path().join(format!("{id}.jsonl"));
        if !transcript.try_exists()? {
            continue;
        }
        let destination = target.join("projects").join(entry.file_name());
        private_dir(&destination)?;
        copy_file(&transcript, &destination.join(format!("{id}.jsonl")))?;
        let companion = entry.path().join(&id);
        if companion.try_exists()? {
            copy_directory(&companion, &destination.join(&id))?;
        }
        copied = true;
    }
    if !copied {
        return Err(io::Error::other(format!(
            "Claude's transcript for {id} was not found in {}. Restore the transcript before retrying the handoff.",
            source.display()
        )));
    }
    Ok(())
}

fn copy_file(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if !source.symlink_metadata()?.is_file() {
        return Err(io::Error::other(
            "A Claude transcript contains a link or special file. Restore a regular transcript file before retrying the handoff.",
        ));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(target.parent().ok_or_else(|| io::Error::other("The Claude transcript has no destination folder. Check the account home configuration."))?)?;
    std::io::copy(&mut std::fs::File::open(source)?, &mut temporary)?;
    temporary
        .as_file()
        .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    temporary.as_file().sync_all()?;
    temporary.persist(target).map_err(|error| error.error)?;
    Ok(())
}

fn copy_directory(source: &Path, target: &Path) -> io::Result<()> {
    if !source.symlink_metadata()?.is_dir() {
        return Err(io::Error::other(
            "A Claude companion folder is a symbolic link. Restore a regular folder before retrying the handoff.",
        ));
    }
    private_dir(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            copy_directory(&entry.path(), &target.join(entry.file_name()))?;
        } else {
            copy_file(&entry.path(), &target.join(entry.file_name()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_haiku_reviewers_get_the_compaction_window() {
        for (role, agent, model, expected) in [
            (Some("reviewer"), "claude", boblm_tuning::MODEL_HAIKU, true),
            (None, "claude", boblm_tuning::MODEL_HAIKU, false),
            (
                Some("implementer"),
                "claude",
                boblm_tuning::MODEL_SONNET,
                false,
            ),
            (Some("planner"), "claude", boblm_tuning::MODEL_OPUS, false),
            (
                Some("reviewer"),
                "claude",
                boblm_tuning::MODEL_SONNET,
                false,
            ),
            (
                Some("reviewer"),
                "codex",
                boblm_tuning::MODEL_GPT_6_LUNA,
                false,
            ),
        ] {
            let mut command = Command::new("python3");
            command.env("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "inherited");
            configure_reviewer_compaction(&mut command, role, agent, model);
            command.arg("-c").arg(if expected {
                "import os; assert os.environ['CLAUDE_CODE_AUTO_COMPACT_WINDOW']=='100000'"
            } else {
                "import os; assert 'CLAUDE_CODE_AUTO_COMPACT_WINDOW' not in os.environ"
            });
            assert!(
                command.status().await.unwrap().success(),
                "{role:?} {model}"
            );
        }
    }

    #[tokio::test]
    async fn claude_api_key_and_config_home_reach_only_the_api_child() {
        let dir = tempfile::tempdir().unwrap();
        for (account, expected) in [
            (Some(CLAUDE_ACCOUNT_KEY_API_A), "claude-api-a"),
            (Some(CLAUDE_ACCOUNT_KEY_API_B), "claude-api-b"),
            (None, "subscription"),
        ] {
            let api = account.is_some();
            let mut command = Command::new("python3");
            command.env("ANTHROPIC_API_KEY", "inherited-key");
            command.env("ANTHROPIC_AUTH_TOKEN", "inherited-token");
            command.env("CLAUDE_CODE_OAUTH_TOKEN", "inherited-oauth");
            command.env("CLAUDE_CONFIG_DIR", dir.path().join("subscription"));
            configure(
                &mut command,
                dir.path(),
                account,
                api.then(|| "fictional-api-key".into()),
            )
            .unwrap();
            command.arg("-c").arg(if api {
                "import os,sys; assert os.environ['ANTHROPIC_API_KEY']=='fictional-api-key'; assert os.environ['CLAUDE_CONFIG_DIR']==sys.argv[1]; assert 'ANTHROPIC_AUTH_TOKEN' not in os.environ; assert 'CLAUDE_CODE_OAUTH_TOKEN' not in os.environ"
            } else {
                "import os,sys; assert 'ANTHROPIC_API_KEY' not in os.environ; assert os.environ['CLAUDE_CONFIG_DIR']==sys.argv[1]; assert 'ANTHROPIC_AUTH_TOKEN' not in os.environ; assert 'CLAUDE_CODE_OAUTH_TOKEN' not in os.environ"
            }).arg(dir.path().join(expected));
            assert!(command.status().await.unwrap().success());
        }
        assert!(!dir.path().join("claude-api-a/.credentials.json").exists());
        assert!(configure(&mut Command::new("true"), dir.path(), Some("unknown"), None).is_err());
        assert!(
            configure(
                &mut Command::new("true"),
                dir.path(),
                Some(boblm_tuning::CLAUDE_ACCOUNT_KEY_API_A),
                None
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;
    use boblm_store::Store;

    fn setup() -> (tempfile::TempDir, Store, String) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("accounts.sqlite")).unwrap();
        store.create_session("a", "/project", 1).unwrap();
        store.create_session("b", "/project", 1).unwrap();
        let a =
            account_id(dir.path(), CLAUDE_ACCOUNT_KEY_PLAN_A).unwrap_or_else(|| "plan-a-id".into());
        private_dir(&dir.path().join("claude-plan-b")).unwrap();
        std::fs::write(
            dir.path().join("claude-plan-b/.claude.json"),
            r#"{"oauthAccount":{"accountUuid":"plan-b-id"}}"#,
        )
        .unwrap();
        store.set_session_account("a", Some(&a)).unwrap();
        store.set_session_account("b", Some("plan-b-id")).unwrap();
        store
            .set_claude_account_key("b", CLAUDE_ACCOUNT_KEY_PLAN_B)
            .unwrap();
        (dir, store, a)
    }

    fn usage(store: &Store, session: &str, used: f64, reset: i64, observed: i64) {
        store
            .record_event(
                session,
                "agent_event",
                serde_json::json!({"type":"usage","weekly":{"usedPercent":used,"resetsAt":reset}}),
                observed,
            )
            .unwrap();
    }

    #[test]
    fn a_pinned_chat_never_moves_even_when_its_account_has_run_out() {
        let (dir, store, _) = setup();
        let enabled = &[CLAUDE_ACCOUNT_KEY_PLAN_A, CLAUDE_ACCOUNT_KEY_PLAN_B];
        usage(&store, "a", 100.0, 200, 1000);
        usage(&store, "b", 2.0, 300, 1000);
        let session = store
            .reader()
            .unwrap()
            .sessions()
            .unwrap()
            .into_iter()
            .find(|session| session.id == "a")
            .unwrap();
        assert!(
            handoff_target(&store, &session, enabled, 100)
                .unwrap()
                .is_some()
        );
        rusqlite::Connection::open(dir.path().join("accounts.sqlite"))
            .unwrap()
            .execute("UPDATE sessions SET account_pinned = 1 WHERE id = 'a'", [])
            .unwrap();
        assert!(
            handoff_target(&store, &session, enabled, 100)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn claude_accounts_read_their_own_usage_and_never_ping_pong_before_reset() {
        let (_dir, store, _) = setup();
        let enabled = &[CLAUDE_ACCOUNT_KEY_PLAN_A, CLAUDE_ACCOUNT_KEY_PLAN_B];
        usage(&store, "a", 98.0, 200, 1000);
        usage(&store, "b", 2.0, 300, 1000);
        let mut session = store
            .reader()
            .unwrap()
            .sessions()
            .unwrap()
            .into_iter()
            .find(|session| session.id == "a")
            .unwrap();
        let accounts = plan_accounts(&store, enabled).unwrap();
        assert_eq!(accounts[0].used_percent, Some(98.0));
        assert_eq!(accounts[1].used_percent, Some(2.0));
        assert_eq!(
            claude_accounts::choose(&accounts, 100).unwrap().key,
            CLAUDE_ACCOUNT_KEY_PLAN_B
        );
        assert!(
            handoff_target(&store, &session, &[CLAUDE_ACCOUNT_KEY_PLAN_A], 100)
                .unwrap()
                .is_none()
        );
        // New chats stay off A from 98%, but a chat already running on it is not moved at 98%
        // or 99%: only a weekly reading of 100% or a usage-limit mark moves it.
        for (step, used) in [98.0, 99.0, 99.99].into_iter().enumerate() {
            usage(&store, "a", used, 200, 1001 + step as i64);
            assert!(
                handoff_target(&store, &session, enabled, 100)
                    .unwrap()
                    .is_none(),
                "{used}"
            );
        }
        usage(&store, "a", 100.0, 200, 1500);
        let change = handoff_target(&store, &session, enabled, 100)
            .unwrap()
            .unwrap();
        assert_eq!(change.target, CLAUDE_ACCOUNT_KEY_PLAN_B);
        assert_eq!(change.account_id.as_deref(), Some("plan-b-id"));
        store.handoff_claude_account("a", &change, 1000).unwrap();
        session.account_key = Some(CLAUDE_ACCOUNT_KEY_PLAN_B.into());
        // A bonus lowers A's usage within its existing reset window. Returning still
        // pays a full context cache miss, so the durable exclusion wins.
        store.set_session_account("b", Some("plan-b-id")).unwrap();
        usage(&store, "b", 100.0, 300, 2000);
        store.create_session("a-reading", "/project", 1).unwrap();
        let id = account_id(_dir.path(), CLAUDE_ACCOUNT_KEY_PLAN_A)
            .unwrap_or_else(|| "plan-a-id".into());
        store.set_session_account("a-reading", Some(&id)).unwrap();
        usage(&store, "a-reading", 10.0, 200, 2000);
        assert!(
            handoff_target(&store, &session, enabled, 150)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            handoff_target(&store, &session, enabled, 201)
                .unwrap()
                .unwrap()
                .target,
            CLAUDE_ACCOUNT_KEY_PLAN_A
        );
    }

    #[test]
    fn claude_api_accounts_use_configuration_order_and_individual_exhaustion() {
        let (_dir, store, _) = setup();
        let enabled = &[CLAUDE_ACCOUNT_KEY_API_A, CLAUDE_ACCOUNT_KEY_API_B];
        assert_eq!(
            choose_api_from(&store, enabled, 100).unwrap(),
            Some(CLAUDE_ACCOUNT_KEY_API_A)
        );
        store
            .exhaust_claude_account("a", CLAUDE_ACCOUNT_KEY_API_A, 200, false)
            .unwrap();
        assert_eq!(
            choose_api_from(&store, enabled, 100).unwrap(),
            Some(CLAUDE_ACCOUNT_KEY_API_B)
        );
        store
            .exhaust_claude_account("a", CLAUDE_ACCOUNT_KEY_API_B, 300, false)
            .unwrap();
        assert!(choose_api_from(&store, enabled, 100).unwrap().is_none());
        assert_eq!(
            choose_api_from(&store, enabled, 200).unwrap(),
            Some(CLAUDE_ACCOUNT_KEY_API_A)
        );
    }

    #[test]
    fn claude_transcript_copy_keeps_project_paths_and_companions_only() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        let id = uuid::Uuid::new_v4().to_string();
        let project = source.join("projects/-work-dir");
        std::fs::create_dir_all(project.join(&id).join("subagents")).unwrap();
        std::fs::write(project.join(format!("{id}.jsonl")), "transcript").unwrap();
        std::fs::write(
            project.join(&id).join("subagents/agent-a.jsonl"),
            "subagent",
        )
        .unwrap();
        std::fs::write(project.join("unrelated.jsonl"), "other chat").unwrap();
        std::fs::write(source.join(".credentials.json"), "never copy").unwrap();
        copy_transcript(&source, &target, &id).unwrap();
        assert_eq!(
            std::fs::read_to_string(
                target
                    .join("projects/-work-dir")
                    .join(format!("{id}.jsonl"))
            )
            .unwrap(),
            "transcript"
        );
        assert_eq!(
            std::fs::read_to_string(
                target
                    .join("projects/-work-dir")
                    .join(&id)
                    .join("subagents/agent-a.jsonl")
            )
            .unwrap(),
            "subagent"
        );
        assert!(!target.join(".credentials.json").exists());
        assert!(!target.join("projects/-work-dir/unrelated.jsonl").exists());
        assert!(copy_transcript(&source, &target, "../../secret").is_err());
        assert!(copy_transcript(&source, &target, &uuid::Uuid::new_v4().to_string()).is_err());
        std::fs::write(project.join(format!("{id}.jsonl")), "newer transcript").unwrap();
        copy_transcript(&source, &target, &id).unwrap();
        assert_eq!(
            std::fs::read_to_string(
                target
                    .join("projects/-work-dir")
                    .join(format!("{id}.jsonl"))
            )
            .unwrap(),
            "newer transcript"
        );
    }

    #[tokio::test]
    async fn claude_plan_b_config_preserves_session_id_and_strips_api_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let mut command = Command::new("python3");
        command
            .env(SESSION_ID_ENV, "session-1")
            .env("ANTHROPIC_API_KEY", "inherited")
            .env("ANTHROPIC_AUTH_TOKEN", "inherited");
        configure(
            &mut command,
            dir.path(),
            Some(CLAUDE_ACCOUNT_KEY_PLAN_B),
            None,
        )
        .unwrap();
        command.arg("-c").arg("import os,sys; assert os.environ['CLAUDE_CONFIG_DIR']==sys.argv[1]; assert os.environ['BOBLM_SESSION_ID']=='session-1'; assert 'ANTHROPIC_API_KEY' not in os.environ; assert 'ANTHROPIC_AUTH_TOKEN' not in os.environ").arg(dir.path().join("claude-plan-b"));
        assert!(command.status().await.unwrap().success());
    }
    fn fill_account(
        store: &Store,
        account: &str,
        model: &str,
        count: usize,
        prefix: &str,
    ) -> Vec<String> {
        let project = store.reader().unwrap().sessions().unwrap()[0]
            .project_id
            .clone()
            .unwrap();
        (0..count)
            .map(|index| {
                let id = format!("{prefix}-{index}");
                store
                    .create_session_in(boblm_store::NewSession {
                        id: &id,
                        project_id: &project,
                        name: "Owner",
                        agent: "claude",
                        model,
                        effort: None,
                        speed: None,
                        created_at: 1,
                    })
                    .unwrap();
                store.set_claude_account_key(&id, account).unwrap();
                id
            })
            .collect()
    }

    #[test]
    fn provider_caps_claude_plan_filters_full_accounts_before_reset_first_selection() {
        let (_dir, store, _) = setup();
        let enabled = &[CLAUDE_ACCOUNT_KEY_PLAN_A, CLAUDE_ACCOUNT_KEY_PLAN_B];
        usage(&store, "a", 2.0, 300, 1000);
        usage(&store, "b", 4.0, 200, 1000);
        assert_eq!(
            choose_plan_for_spawn(&store, enabled, 100).unwrap(),
            CLAUDE_ACCOUNT_KEY_PLAN_B
        );
        let route = crate::role_spawn::resolve_route(
            &store,
            Role::Planner,
            Difficulty::Simple,
            EnabledAccounts {
                plan: &[CLAUDE_ACCOUNT_KEY_PLAN_A, CLAUDE_ACCOUNT_KEY_PLAN_B],
                api: &[],
            },
        )
        .unwrap();
        assert_eq!(route.account_key, Some(CLAUDE_ACCOUNT_KEY_PLAN_B));
        let a = fill_account(
            &store,
            CLAUDE_ACCOUNT_KEY_PLAN_A,
            MODEL_SONNET,
            MAX_OPEN_CLAUDE_PLAN_AGENTS - 1,
            "full-a",
        );
        assert_eq!(
            choose_plan_for_spawn(&store, enabled, 100).unwrap(),
            CLAUDE_ACCOUNT_KEY_PLAN_B
        );
        store.set_archived(&a[0], true).unwrap();
        let b = fill_account(
            &store,
            CLAUDE_ACCOUNT_KEY_PLAN_B,
            MODEL_OPUS,
            MAX_OPEN_CLAUDE_PLAN_AGENTS - 1,
            "full-b",
        );
        assert_eq!(
            choose_plan_for_spawn(&store, enabled, 100).unwrap(),
            CLAUDE_ACCOUNT_KEY_PLAN_A
        );
        store.set_archived(&a[0], false).unwrap();
        // Only the Claude accounts are under test; the Codex plan step is out of the way.
        store
            .mark_role_step_exhausted(StepId::PlannerCodexPlan, 4_000_000_000, 1, "fixture")
            .unwrap();
        let route_error = crate::role_spawn::resolve_route(
            &store,
            Role::Planner,
            Difficulty::Simple,
            EnabledAccounts {
                plan: &[CLAUDE_ACCOUNT_KEY_PLAN_A, CLAUDE_ACCOUNT_KEY_PLAN_B],
                api: &[],
            },
        )
        .unwrap_err();
        assert!(
            route_error.contains("Claude plan account A"),
            "{route_error}"
        );
        assert!(
            route_error.contains("Claude plan account B"),
            "{route_error}"
        );
        let error = choose_plan_for_spawn(&store, enabled, 100).unwrap_err();
        assert!(error.contains("Claude plan account A"), "{error}");
        assert!(error.contains("Claude plan account B"), "{error}");
        // Owner selection is allowed even when both accounts exceed the spawn caps.
        assert_eq!(
            choose_plan(&store, enabled, 100).unwrap(),
            CLAUDE_ACCOUNT_KEY_PLAN_B
        );
        store.set_archived(&b[0], true).unwrap();
        assert_eq!(
            choose_plan_for_spawn(&store, enabled, 100).unwrap(),
            CLAUDE_ACCOUNT_KEY_PLAN_B
        );
        // The allowance cutoff still excludes B despite its earlier reset.
        usage(&store, "b", 100.0, 200, 2000);
        store.set_archived(&a[0], true).unwrap();
        assert_eq!(
            choose_plan_for_spawn(&store, enabled, 100).unwrap(),
            CLAUDE_ACCOUNT_KEY_PLAN_A
        );
    }

    #[test]
    fn provider_caps_haiku_uses_configuration_order_skipping_full_accounts() {
        let (_dir, store, _) = setup();
        let enabled = &[CLAUDE_ACCOUNT_KEY_API_A, CLAUDE_ACCOUNT_KEY_API_B];
        let a = fill_account(
            &store,
            CLAUDE_ACCOUNT_KEY_API_A,
            MODEL_HAIKU,
            MAX_OPEN_HAIKU_API_AGENTS,
            "api-a",
        );
        assert_eq!(
            choose_api_from(&store, enabled, 100).unwrap(),
            Some(CLAUDE_ACCOUNT_KEY_API_B)
        );
        let b = fill_account(
            &store,
            CLAUDE_ACCOUNT_KEY_API_B,
            MODEL_HAIKU,
            MAX_OPEN_HAIKU_API_AGENTS,
            "api-b",
        );
        assert_eq!(choose_api_from(&store, enabled, 100).unwrap(), None);
        store.set_archived(&a[0], true).unwrap();
        store.set_archived(&b[0], true).unwrap();
        assert_eq!(
            choose_api_from(&store, enabled, 100).unwrap(),
            Some(CLAUDE_ACCOUNT_KEY_API_A)
        );
        assert_eq!(
            choose_api_from(
                &store,
                &[CLAUDE_ACCOUNT_KEY_API_B, CLAUDE_ACCOUNT_KEY_API_A],
                100
            )
            .unwrap(),
            Some(CLAUDE_ACCOUNT_KEY_API_B)
        );
    }
}
