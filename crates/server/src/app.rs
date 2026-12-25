use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use boblm_protocol::client::*;
use boblm_runner::{DriverFactory, RunningSession, SessionHandle, events::wire_status};
use boblm_store::{Session, Store};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
use subtle::ConstantTimeEq;
use tokio::sync::{Mutex, watch};
use tower_http::{
    compression::{
        CompressionLayer,
        predicate::{Predicate, SizeAbove},
    },
    services::ServeDir,
};

pub type ApiResult<T> = Result<Json<T>, ApiError>;
/// What an archive request did to the chat (ADR 0056).
pub enum ArchiveOutcome {
    Archived,
    /// The chat was a throwaway, so it was deleted. Carries its last status, marked archived, or
    /// a placeholder when the chat was already gone or its status could not be read.
    Deleted(Box<SessionStatus>),
}
/// The status a deleted throwaway reports: its last one, marked archived, or an empty placeholder
/// when it was already gone or could not be read. The list stream tells the browser it is gone.
fn deleted_status(last: Option<SessionStatus>) -> SessionStatus {
    let mut status = last.unwrap_or_else(|| SessionStatus {
        account_key: None,
        prompt_suggestion: None,
        jobs: None,
        usage: None,
        account_usage: None,
        selection_pending: false,
        held_reason: None,
        queue_held: false,
        running: false,
        turn_active: false,
        stopping: false,
        queued: 0,
        dispatching: 0,
        uncertain: 0,
        rejected: 0,
        archived: true,
        model: String::new(),
        effort: None,
        speed: None,
    });
    status.archived = true;
    status
}
#[derive(Debug)]
pub struct ApiError(
    pub(crate) StatusCode,
    pub(crate) &'static str,
    pub(crate) String,
);
impl ApiError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, "invalid_request", message.into())
    }
    fn chat_deleting(id: &str) -> Self {
        Self(
            StatusCode::CONFLICT,
            "chat_deleting",
            format!(
                "Chat {} is being deleted. Reload the chat list after deletion finishes.",
                shown(id)
            ),
        )
    }
    pub(crate) fn internal(error: impl std::fmt::Display) -> Self {
        Self::internal_while("finish that request", error)
    }
    /// A fault on the server. Says what it was doing and why it failed; the owner is the
    /// only reader, so the cause is included rather than hidden.
    pub(crate) fn internal_while(doing: &str, error: impl std::fmt::Display) -> Self {
        let error = boblm_protocol::client::cause(error);
        eprintln!("server: could not {doing}: {error}.");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            format!(
                "The server could not {doing}: {error}. This is a fault on the server, not a problem with your input; the server log has the details."
            ),
        )
    }
}
impl std::fmt::Display for ApiError {
    /// The sentence the owner reads; never a debug dump of the error.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.2)
    }
}
impl From<boblm_runner::Error> for ApiError {
    fn from(error: boblm_runner::Error) -> Self {
        match error {
            boblm_runner::Error::Invalid(message) => Self::invalid(message),
            boblm_runner::Error::Store(boblm_store::Error::MessageConflict) => Self(
                StatusCode::CONFLICT,
                "message_conflict",
                "That message ID was already used for different text, attachments or a different chat. To retry a message, resend it unchanged with the same ID; for a new message, use a new ID.".into(),
            ),
            boblm_runner::Error::Store(error) => Self::from(error),
            boblm_runner::Error::Closed => Self(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "This chat's task is not running right now, which usually means the server is shutting down. Try again in a moment.".into(),
            ),
            error => Self::internal(error),
        }
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(ErrorInfo {
                code: self.1.into(),
                message: self.2,
            }),
        )
            .into_response()
    }
}

#[derive(Default)]
struct PeerOperations {
    closing: bool,
    tasks: tokio::task::JoinSet<()>,
}

#[derive(Default)]
struct SessionRegistry {
    running: BTreeMap<String, RunningSession>,
    deleting: BTreeMap<String, Arc<ChatDeletion>>,
    closing: bool,
}

struct ChatDeletion {
    agent: Option<boblm_store::AgentDeletionReceipt>,
    finished: watch::Receiver<bool>,
}

impl SessionRegistry {
    fn check_not_deleting(&self, id: &str) -> Result<(), ApiError> {
        if self.deleting.contains_key(id) {
            return Err(ApiError::chat_deleting(id));
        }
        Ok(())
    }
}

/// Compress only JSON replies. Event streams must reach the browser as they are produced, and files
/// are already in whatever form they were uploaded in.
#[derive(Clone, Copy)]
struct JsonOnly;
impl Predicate for JsonOnly {
    fn should_compress<B>(&self, response: &axum::http::Response<B>) -> bool
    where
        B: axum::body::HttpBody,
    {
        response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with("application/json"))
    }
}
pub struct App {
    pub(crate) role_routing: tokio::sync::Mutex<()>,
    pub(crate) question_delivery: tokio::sync::Mutex<()>,
    pub(crate) store: Store,
    pub(crate) factory: Arc<dyn DriverFactory>,
    pub(crate) external_runners: bool,
    /// Chats with a Claude account move in progress; one move per chat at a time.
    pub(crate) claude_moves: std::sync::Mutex<std::collections::BTreeSet<String>>,
    sessions: Mutex<SessionRegistry>,
    token: String,
    peer_operations: Mutex<PeerOperations>,
    scheduler: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub(crate) notification_task: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub(crate) notifications: std::sync::Mutex<crate::notifications::Notifications>,
    pub(crate) browser_reloads: std::sync::Mutex<crate::browser_reload::BrowserReloads>,
    /// Held while a due occurrence is settled and while a schedule is cancelled.
    pub(crate) schedule_claim: tokio::sync::Mutex<()>,
    claude_accounts: std::sync::Mutex<crate::claude_account::EnabledAccounts>,
    /// Test seam: overrides whether an explicit API account's key can be read.
    api_keys_for_tests: std::sync::Mutex<Option<bool>>,
    role_subagents_enabled: std::sync::atomic::AtomicBool,
    subagent_grading_enabled: std::sync::atomic::AtomicBool,
    pub(crate) subagent_prune_at: std::sync::atomic::AtomicI64,
}
impl App {
    pub async fn open(
        store: Store,
        factory: Arc<dyn DriverFactory>,
        token: String,
    ) -> Result<Arc<Self>, boblm_runner::Error> {
        if token.len() < 16 || token.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err(boblm_runner::Error::Invalid(
                "bearer token must contain at least 16 non-whitespace bytes".into(),
            ));
        }
        let source = store.clone();
        let existing = tokio::task::spawn_blocking(move || source.reader()?.sessions()).await??;
        let mut sessions = BTreeMap::new();
        for session in existing {
            sessions.insert(
                session.id.clone(),
                RunningSession::start(store.clone(), &session.id, factory.clone()).await?,
            );
        }
        Ok(Arc::new(Self {
            role_routing: tokio::sync::Mutex::new(()),
            question_delivery: tokio::sync::Mutex::new(()),
            store,
            external_runners: factory.external_runners(),
            claude_moves: std::sync::Mutex::new(Default::default()),
            factory,
            sessions: Mutex::new(SessionRegistry {
                running: sessions,
                ..Default::default()
            }),
            token,
            peer_operations: Mutex::new(PeerOperations::default()),
            scheduler: std::sync::Mutex::new(None),
            notification_task: std::sync::Mutex::new(None),
            notifications: std::sync::Mutex::new(Default::default()),
            browser_reloads: std::sync::Mutex::new(Default::default()),
            schedule_claim: tokio::sync::Mutex::new(()),
            role_subagents_enabled: std::sync::atomic::AtomicBool::new(
                boblm_tuning::ROLE_SUBAGENTS_ENABLED,
            ),
            subagent_grading_enabled: std::sync::atomic::AtomicBool::new(
                boblm_tuning::SUBAGENT_GRADING_ENABLED,
            ),
            claude_accounts: std::sync::Mutex::new(Default::default()),
            api_keys_for_tests: std::sync::Mutex::new(None),
            subagent_prune_at: std::sync::atomic::AtomicI64::new(0),
        }))
    }
    pub(crate) fn claude_accounts(&self) -> crate::claude_account::EnabledAccounts {
        *self
            .claude_accounts
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// Test seam: production defaults to the enabled account lists in tuning.
    #[doc(hidden)]
    pub fn set_claude_accounts_for_tests(
        &self,
        plan: &'static [&'static str],
        api: &'static [&'static str],
    ) {
        *self
            .claude_accounts
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            crate::claude_account::EnabledAccounts { plan, api };
    }

    /// Test seam: `Some(available)` replaces reading an API account's key from SOPS.
    #[doc(hidden)]
    pub fn set_api_keys_available_for_tests(&self, available: Option<bool>) {
        *self
            .api_keys_for_tests
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = available;
    }

    /// The hard limits on an explicit account: it must be enabled and configured, and an API
    /// account needs a readable key. Policy that shapes regular routing (plan allowance
    /// cutoffs, API headroom, routing flags, exhaustion marks) does not apply (ADR 0058).
    pub(crate) async fn check_explicit_account(
        &self,
        model: &str,
        account: &str,
    ) -> Result<(), String> {
        use boblm_tuning::*;
        let enabled = self.claude_accounts();
        let claude = [
            CLAUDE_ACCOUNT_KEY_PLAN_A,
            CLAUDE_ACCOUNT_KEY_PLAN_B,
            CLAUDE_ACCOUNT_KEY_API_A,
            CLAUDE_ACCOUNT_KEY_API_B,
        ]
        .contains(&account);
        if claude && !enabled.plan.contains(&account) && !enabled.api.contains(&account) {
            return Err(format!(
                "The Claude account {account} is not enabled on this server. Enabled accounts: {}. Name one of those, or omit account for normal routing.",
                enabled
                    .plan
                    .iter()
                    .chain(enabled.api)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if [CODEX_ACCOUNT_KEY_PLAN, CODEX_ACCOUNT_KEY_API].contains(&account)
            && boblm_codex_driver::account::home_for_key(account).is_none()
        {
            return Err(format!(
                "The Codex account {account} has no home configured in CODEX_ACCOUNT_HOMES in crates/tuning. Configure it, or omit account for normal routing."
            ));
        }
        let pi = pi_provider(model);
        let keyed = pi.is_some()
            || [
                CODEX_ACCOUNT_KEY_API,
                CLAUDE_ACCOUNT_KEY_API_A,
                CLAUDE_ACCOUNT_KEY_API_B,
            ]
            .contains(&account);
        if !keyed {
            return Ok(());
        }
        let forced = *self
            .api_keys_for_tests
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let outcome = match forced {
            Some(true) => Ok(()),
            Some(false) => Err("The test key is unavailable.".to_owned()),
            None if let Some(provider) = pi => {
                // The same entry `pi::spawn` extracts for the model's own provider.
                let key = vec![provider.api_key_env.to_owned()];
                crate::secrets::read_secret(PI_SOPS_FILE, &key, std::path::Path::new("/"))
                    .await
                    .map(drop)
            }
            None if account == CODEX_ACCOUNT_KEY_API => {
                crate::web::openai_api_key().await.map(drop)
            }
            None => crate::claude_account::api_key(account).await.map(drop),
        };
        outcome.map_err(|error| {
            format!("The API key for {account} is not available: {error} The chat was not started. Fix the key, or omit account for normal routing.")
        })
    }

    pub(crate) fn subagent_grading_enabled(&self) -> bool {
        self.subagent_grading_enabled
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Test seam: the production default is `SUBAGENT_GRADING_ENABLED`.
    #[doc(hidden)]
    pub fn set_subagent_grading_enabled_for_tests(&self, enabled: bool) {
        self.subagent_grading_enabled
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn role_subagents_enabled(&self) -> bool {
        self.role_subagents_enabled
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Test seam: the production default is `ROLE_SUBAGENTS_ENABLED`.
    #[doc(hidden)]
    pub fn set_role_subagents_enabled_for_tests(&self, enabled: bool) {
        self.role_subagents_enabled
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) async fn spawn_peer(
        self: &Arc<Self>,
        request: boblm_store::PeerSpawn,
    ) -> Result<(SessionInfo, bool), String> {
        let mut operations = self.peer_operations.lock().await;
        if operations.closing {
            return Err("Server is shutting down".into());
        }
        while let Some(outcome) = operations.tasks.try_join_next() {
            if let Err(error) = outcome {
                eprintln!("peer spawn task: {error}");
            }
        }
        if operations.tasks.len() >= boblm_tuning::MAX_PEER_SPAWNS_IN_FLIGHT {
            return Err(format!(
                "The peer could not be created because the limit of {} concurrent peer creations has been reached. Wait for current creations to finish, then retry with the same requestId.",
                boblm_tuning::MAX_PEER_SPAWNS_IN_FLIGHT
            ));
        }
        let (reply, receive) = tokio::sync::oneshot::channel();
        let app = self.clone();
        operations.tasks.spawn(async move {
            let outcome = async {
                let id = request.request_id.clone();
                let store = app.store.clone();
                let mut registry = app.sessions.lock().await;
                for id in [
                    Some(id.as_str()),
                    Some(request.caller.as_str()),
                    request.root_session_id.as_deref(),
                    request.parent_session_id.as_deref(),
                ].into_iter().flatten() {
                    registry.check_not_deleting(id).map_err(|error| error.to_string())?;
                }
                let created = tokio::task::spawn_blocking(move || store.spawn_peer(request))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                if !registry.running.contains_key(&id) {
                    let runner = RunningSession::start(app.store.clone(), &id, app.factory.clone())
                        .await
                        .map_err(|e| format!(
                            "Spawn {id} persisted but Runner is unavailable; inspect before retrying: {e}"
                        ))?;
                    registry.running.insert(id.clone(), runner);
                }
                let handle = registry.running.get(&id).ok_or("Spawned session missing")?.handle();
                drop(registry);
                // Only a new creation releases its first input. Retried receipts
                // never release a recovered or explicitly held queue.
                if created {
                    handle.resume().await.map_err(|e| format!(
                        "Spawn {id} persisted; inspect before retrying: {e}"
                    ))?;
                }
                let store = app.store.clone();
                let lookup = id.clone();
                let session = tokio::task::spawn_blocking(move || store.reader()?.sessions())
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|s| s.id == lookup)
                    .ok_or("Spawned session missing")?;
                let info = app.info(session).await.map_err(|_| format!(
                    "Spawn {id} persisted; could not read its state"
                ))?;
                Ok((info, created))
            }.await;
            let _ = reply.send(outcome);
        });
        drop(operations);
        receive.await.map_err(|_| {
            "Peer creation task stopped; inspect its request ID before retrying".to_string()
        })?
    }
    pub(crate) fn keep_scheduler(&self, task: tokio::task::JoinHandle<()>) {
        if let Ok(mut slot) = self.scheduler.lock()
            && let Some(old) = slot.replace(task)
        {
            old.abort();
        }
    }
    pub(crate) fn agent_token(&self, id: &str) -> String {
        crate::mcp::session_token(&self.token, id)
    }
    pub fn router(self: &Arc<Self>, root: Option<PathBuf>) -> Router {
        let commands = Router::new()
            .route("/commands/listSessions", post(list_sessions))
            .route("/commands/runtimeCapabilities", post(runtime_capabilities))
            .route("/commands/chatHistory", post(chat_history))
            .route(
                "/commands/subagentHistory",
                post(crate::subagent_history::history),
            )
            .route("/commands/addProject", post(add_project))
            .route("/commands/renameProject", post(rename_project))
            .route("/commands/listDirectories", post(list_directories))
            .route("/commands/createDirectory", post(create_directory))
            .route("/commands/removeProject", post(remove_project))
            .route("/commands/reorderProjects", post(reorder_projects))
            .route("/commands/reorderChats", post(reorder_chats))
            .route("/commands/createSession", post(create_session))
            .route("/commands/renameSession", post(rename_session))
            .route("/commands/deleteSession", post(delete_session))
            .route("/commands/submitSecret", post(submit_secret))
            .route("/commands/pushConfig", post(crate::notifications::config))
            .route(
                "/commands/subscribePush",
                post(crate::notifications::subscribe),
            )
            .route(
                "/commands/unsubscribePush",
                post(crate::notifications::unsubscribe),
            )
            .route(
                "/commands/chatPresence",
                post(crate::notifications::presence),
            )
            .route("/commands/accountUsage", post(crate::account_usage::list))
            .route("/commands/listQuestions", post(crate::questions::list))
            .route("/commands/answerQuestion", post(crate::questions::answer))
            .route(
                "/commands/discussQuestionLater",
                post(crate::questions::discuss_later),
            )
            .route("/commands/sendMessage", post(send_message))
            .route("/commands/setModel", post(set_model))
            .route("/commands/setIdleNudge", post(set_idle_nudge))
            .route("/commands/keepChat", post(keep_chat))
            .route("/commands/retryMessage", post(retry_message))
            .route("/commands/stopSession", post(stop_session))
            .route("/commands/archiveSession", post(archive_session))
            .route(
                "/commands/moveClaudeAccount",
                post(crate::claude_move::move_account),
            )
            .route("/commands/reopenSession", post(reopen_session))
            .route("/commands/resumeSession", post(resume_session))
            .route("/sessions/{id}/events", get(session_events))
            .route(
                "/sessions/{id}/uploads/{upload_id}",
                get(crate::uploads::download),
            )
            .with_state(self.clone())
            .merge(crate::sse::list_router(self.store.clone()))
            .layer(middleware::from_fn_with_state(self.clone(), authorize))
            .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
            // Chat history and the chat list are large JSON; event streams and files are left alone.
            .layer(CompressionLayer::new().compress_when(SizeAbove::new(1024).and(JsonOnly)));
        // Uploads stream to disk and enforce their own limit, so they skip the JSON cap.
        let uploads = Router::new()
            .route(
                "/sessions/{id}/uploads/{upload_id}",
                axum::routing::put(crate::uploads::upload),
            )
            .with_state(self.clone())
            .layer(middleware::from_fn_with_state(self.clone(), authorize))
            .layer(DefaultBodyLimit::disable());
        let router = Router::new()
            .merge(commands)
            .merge(uploads)
            .merge(crate::mcp::router(self.clone()));
        match root {
            Some(root) => {
                router.fallback_service(ServeDir::new(root).append_index_html_on_directories(true))
            }
            None => router.fallback(get(crate::assets::serve)),
        }
    }
    /// The chat's runner handle, for tests that drive a chat directly.
    pub async fn handle_for_tests(&self, id: &str) -> SessionHandle {
        self.handle(id).await.expect("the test chat exists")
    }
    pub(crate) async fn handle(&self, id: &str) -> Result<SessionHandle, ApiError> {
        let registry = self.sessions.lock().await;
        registry.check_not_deleting(id)?;
        if let Some(runner) = registry.running.get(id) {
            return Ok(runner.handle());
        }
        drop(registry);
        let (store, lookup) = (self.store.clone(), id.to_owned());
        if tokio::task::spawn_blocking(move || store.reader()?.is_handoff_replacement(&lookup))
            .await
            .map_err(ApiError::internal)??
        {
            return self.ensure_handoff_runner(id).await;
        }
        Err(ApiError(
            StatusCode::NOT_FOUND,
            "not_found",
            format!(
                "There is no chat with ID {} on this server. It may have been removed or the ID is wrong; reload the list to see the current chats.",
                boblm_protocol::client::shown(id)
            ),
        ))
    }
    pub(crate) async fn delivery_target(&self, id: &str) -> Result<String, ApiError> {
        let (store, id) = (self.store.clone(), id.to_owned());
        Ok(
            tokio::task::spawn_blocking(move || store.reader()?.delivery_target(&id))
                .await
                .map_err(ApiError::internal)??,
        )
    }

    pub(crate) async fn ensure_handoff_runner(&self, id: &str) -> Result<SessionHandle, ApiError> {
        let mut registry = self.sessions.lock().await;
        registry.check_not_deleting(id)?;
        if let Some(runner) = registry.running.get(id) {
            return Ok(runner.handle());
        }
        if registry.closing {
            return Err(boblm_runner::Error::Closed.into());
        }
        let (store, lookup) = (self.store.clone(), id.to_owned());
        if !tokio::task::spawn_blocking(move || store.reader()?.is_handoff_replacement(&lookup))
            .await
            .map_err(ApiError::internal)??
        {
            return Err(ApiError(
                StatusCode::NOT_FOUND,
                "not_found",
                "The handoff replacement was deleted. Reload the chat list.".into(),
            ));
        }
        let runner = RunningSession::start(self.store.clone(), id, self.factory.clone()).await?;
        let handle = runner.handle();
        registry.running.insert(id.to_owned(), runner);
        Ok(handle)
    }

    pub(crate) async fn delivery_handle(&self, id: &str) -> Result<SessionHandle, ApiError> {
        let target = self.delivery_target(id).await?;
        if target == id {
            self.handle(&target).await
        } else {
            self.ensure_handoff_runner(&target).await
        }
    }

    /// A moved receipt is a definitive refusal. Lost runner replies are still uncertain.
    pub(crate) async fn deliver<T, F, Fut>(
        &self,
        id: &str,
        mut send: F,
    ) -> Result<(String, T, SessionHandle), ApiError>
    where
        F: FnMut(SessionHandle) -> Fut,
        Fut: std::future::Future<Output = boblm_runner::Result<T>>,
    {
        let mut target = self.delivery_target(id).await?;
        loop {
            let handle = match self.handle(&target).await {
                Ok(handle) => handle,
                Err(error) if error.0 == StatusCode::NOT_FOUND => {
                    let resolved = self.delivery_target(&target).await?;
                    if resolved == target {
                        return Err(error);
                    }
                    target = resolved;
                    continue;
                }
                Err(error) => return Err(error),
            };
            match send(handle.clone()).await {
                Ok(value) => return Ok((target, value, handle)),
                Err(boblm_runner::Error::Store(boblm_store::Error::ChatMoved(next))) => {
                    target = self.delivery_target(&next).await?;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// A chat's published status with its account readings read fresh from the account row.
    pub(crate) async fn status_with_account(
        &self,
        handle: &SessionHandle,
        session_id: &str,
    ) -> Result<SessionStatus, ApiError> {
        let mut status = wire_status(handle.published_status()?)?;
        let store = self.store.clone();
        let id = session_id.to_owned();
        status.account_usage =
            tokio::task::spawn_blocking(move || store.reader()?.account_usage_for_session(&id))
                .await
                .map_err(ApiError::internal)??;
        Ok(status)
    }
    /// Archive a root and stop its subagent runners too. The store also cascades the
    /// database rows, so a runner that is not attached still ends archived. A throwaway chat is
    /// deleted instead (ADR 0056), and so are a root's throwaway subagents, but only after the
    /// archive limits have passed the root, so a refused archive deletes nothing.
    pub(crate) async fn archive_cascade(
        self: &Arc<Self>,
        id: &str,
        archived: bool,
    ) -> Result<ArchiveOutcome, ApiError> {
        if archived {
            let (store, chat) = (self.store.clone(), id.to_owned());
            let (gone, throwaway, source) =
                tokio::task::spawn_blocking(move || -> Result<_, boblm_store::Error> {
                    let reader = store.reader()?;
                    Ok((
                        reader.session_deleted(&chat)? && reader.deleted_throwaway(&chat)?,
                        reader.is_throwaway(&chat)?,
                        reader.is_handoff_source(&chat)?,
                    ))
                })
                .await
                .map_err(ApiError::internal)??;
            // A retry after the throwaway was deleted answers as the first request did.
            if gone {
                return Ok(ArchiveOutcome::Deleted(Box::new(deleted_status(None))));
            }
            // A handoff source keeps the normal handoff lifecycle: its replacement's message
            // refers to it, and the server deletes it a week after the handoff.
            if throwaway && !source {
                // The chat is deleted whether or not its status can be read, so a failed read
                // reports a placeholder rather than failing the request.
                let last = self.status_with_account_for(id).await.ok();
                delete_chat(self, id.to_owned()).await?;
                return Ok(ArchiveOutcome::Deleted(Box::new(deleted_status(last))));
            }
        }
        let (id, _, _) = self
            .deliver(id, |handle| async move { handle.archive(archived).await })
            .await?;
        if !archived {
            return Ok(ArchiveOutcome::Archived);
        }
        let (store, root) = (self.store.clone(), id.clone());
        let (subagents, throwaways) =
            tokio::task::spawn_blocking(move || -> Result<_, boblm_store::Error> {
                let reader = store.reader()?;
                Ok((
                    reader.subagents_of_root(&root)?,
                    reader.throwaway_subagents(&root)?,
                ))
            })
            .await
            .map_err(ApiError::internal)??;
        for subagent in subagents.iter().filter(|s| !throwaways.contains(s)) {
            let handle = self
                .sessions
                .lock()
                .await
                .running
                .get(subagent)
                .map(|s| s.handle());
            if let Some(handle) = handle {
                match handle.archive(true).await {
                    Ok(()) | Err(boblm_runner::Error::Store(boblm_store::Error::ChatMoved(_))) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        // The store never archives a throwaway subagent, including one spawned while the root
        // was being archived, so these are all still present and are deleted now.
        for subagent in throwaways {
            delete_chat(self, subagent).await?;
        }
        Ok(ArchiveOutcome::Archived)
    }
    /// A chat's status for a reply, read before the chat is deleted.
    async fn status_with_account_for(&self, id: &str) -> Result<SessionStatus, ApiError> {
        let handle = self.handle(id).await?;
        self.status_with_account(&handle, id).await
    }
    pub(crate) async fn info(&self, session: Session) -> Result<SessionInfo, ApiError> {
        let handle = self.handle(&session.id).await?;
        let status = self.status_with_account(&handle, &session.id).await?;
        let subagents = if session.parent_session_id.is_none() && session.root_session_id.is_none()
        {
            let store = self.store.clone();
            let id = session.id.clone();
            let counts = tokio::task::spawn_blocking(move || store.reader()?.subagent_summary(&id))
                .await
                .map_err(ApiError::internal)??;
            let count = |value: i64| u32::try_from(value).unwrap_or(u32::MAX);
            Some(SubagentSummary {
                open: count(counts.open),
                questions: count(counts.questions),
                failures: count(counts.failures),
                report_failures: count(counts.report_failures),
            })
        } else {
            None
        };
        let project_id = session.project_id.ok_or_else(|| {
            ApiError::internal(format!(
                "Chat {} has no project, which the database should never allow. Its stored record is damaged; archive it and start a new chat in a project.",
                session.id
            ))
        })?;
        Ok(SessionInfo {
            name: session.name,
            session_id: session.id,
            project_id,
            agent: Agent::parse(&session.agent).unwrap_or(Agent::Claude),
            working_directory: session.working_directory,
            agent_session_id: session.agent_session_id,
            parent_session_id: session.parent_session_id,
            root_session_id: session.root_session_id,
            role: session.role,
            idle_nudge_enabled: subagents.is_some().then_some(session.idle_nudge_enabled),
            subagents,
            throwaway: session.throwaway,
            review_flagged: session.review_flagged,
            kept: session.kept,
            created_at: session.created_at,
            status,
        })
    }
    pub async fn shutdown(&self) -> Result<(), boblm_runner::Error> {
        // No prompt may fire into a chat that is being shut down.
        if let Ok(mut slot) = self.scheduler.lock()
            && let Some(task) = slot.take()
        {
            task.abort();
        }
        if let Ok(mut slot) = self.notification_task.lock()
            && let Some(task) = slot.take()
        {
            task.abort();
        }
        let mut operations = self.peer_operations.lock().await;
        operations.closing = true;
        while let Some(outcome) = operations.tasks.join_next().await {
            if let Err(error) = outcome {
                eprintln!("peer spawn task: {error}");
            }
        }
        drop(operations);
        let deletions = {
            let mut registry = self.sessions.lock().await;
            registry.closing = true;
            registry
                .deleting
                .values()
                .map(|deletion| deletion.finished.clone())
                .collect::<Vec<_>>()
        };
        for mut finished in deletions {
            let _ = finished.wait_for(|done| *done).await;
        }
        let sessions = std::mem::take(&mut self.sessions.lock().await.running);
        let mut error = None;
        for (_, session) in sessions {
            if let Err(e) = session.shutdown().await {
                error = Some(e);
            }
        }
        if let Some(error) = error {
            Err(error)
        } else {
            Ok(())
        }
    }
}
async fn authorize(
    State(app): State<Arc<App>>,
    request: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let mut values = request.headers().get_all("authorization").iter();
    let authorized = values
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .is_some_and(|token| bool::from(token.as_bytes().ct_eq(app.token.as_bytes())))
        && values.next().is_none();
    if !authorized {
        return ApiError(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "The server token is missing or wrong. Send it as the header Authorization: Bearer <token>; in the browser, unlock with the token that `boblm init` printed.".into(),
        )
        .into_response();
    }
    next.run(request).await
}
pub(crate) fn body<T: serde::de::DeserializeOwned + CommandBody>(
    bytes: &Bytes,
) -> Result<T, ApiError> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        ApiError::invalid("The request body is not valid UTF-8 text. Commands take a JSON body.")
    })?;
    parse_command(text).map_err(ApiError::invalid)
}
async fn chat_history(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<ChatHistoryPage> {
    let request: ChatHistory = body(&bytes)?;
    let handle = app.handle(&request.session_id).await?;
    let store = app.store.clone();
    let id = request.session_id.clone();
    let newer = request.after.is_some();
    let position = request.before.or(request.after).map(|p| p.0 as i64);
    let page = tokio::task::spawn_blocking(move || {
        store.reader()?.history_page(
            &id,
            position,
            newer,
            i64::from(boblm_tuning::HISTORY_PAGE_SIZE),
        )
    })
    .await
    .map_err(|e| ApiError::internal_while("load chat history", e))?
    .map_err(|e| ApiError::internal_while("load chat history", e))?;
    let wire = |events: Vec<boblm_store::StoredEvent>| -> Result<Vec<StoredEvent>, ApiError> {
        events.into_iter().map(|e| {
            let payload: serde_json::Value = serde_json::from_str(&e.payload).map_err(ApiError::internal)?;
            serde_json::from_value(serde_json::json!({"sessionId":e.session,"seq":e.seq,"kind":e.kind,"payload":payload,"createdAt":e.created_at})).map_err(ApiError::internal)
        }).collect()
    };
    let status = app
        .status_with_account(&handle, &request.session_id)
        .await?;
    let mut reply = ChatHistoryPage {
        session_id: request.session_id,
        partial_id: page.partial_id,
        status,
        cursor: Sequence::try_from(page.cursor as u64).map_err(ApiError::internal)?,
        events: wire(page.events)?,
        context: wire(page.context)?,
        has_more: page.has_more,
    };
    // Large tool outputs can fill a page before its row limit. Keep its nearest edge.
    while serde_json::to_vec(&reply)
        .map_err(ApiError::internal)?
        .len()
        > MAX_BODY_BYTES
    {
        if reply.events.len() <= 1 {
            return Err(ApiError::invalid(
                "This chat message is too large to display. Shorten the tool output before reopening the chat.",
            ));
        }
        if newer {
            reply.events.pop();
        } else {
            reply.events.remove(0);
        }
        reply.has_more = true;
    }
    Ok(Json(reply))
}

/// Deployment checks bind this claim to the actual service PID before skipping
/// legacy idle guards. Provider ownership is fixed when App is constructed.
async fn runtime_capabilities(
    State(app): State<Arc<App>>,
    bytes: Bytes,
) -> ApiResult<serde_json::Value> {
    let _: Empty = body(&bytes)?;
    Ok(Json(
        serde_json::json!({"persistentRunners": app.external_runners, "processId": std::process::id()}),
    ))
}

async fn list_sessions(
    State(app): State<Arc<App>>,
    bytes: Bytes,
) -> ApiResult<ListSessionsResponse> {
    let _: Empty = body(&bytes)?;
    let store = app.store.clone();
    let enabled = app.claude_accounts();
    let (snapshot, suggested_model) = tokio::task::spawn_blocking(move || {
        let snapshot = store.reader()?.session_list_snapshot()?;
        let suggested = crate::role_spawn::suggested_chat_model(&store, enabled);
        Ok::<_, boblm_store::Error>((snapshot, suggested))
    })
    .await
    .map_err(ApiError::internal)??;
    let mut infos = Vec::new();
    for session in snapshot.sessions {
        let id = session.id.clone();
        match app.info(session).await {
            Ok(info) => infos.push(info),
            // A chat being deleted leaves the registry before its row is gone, and a chat can
            // still be loading at startup. Leave it out for this call instead of failing the
            // list for every other chat; the next list call has the settled answer.
            Err(error) if error.1 == "chat_deleting" => {}
            Err(error) if error.0 == StatusCode::NOT_FOUND => eprintln!(
                "server: left chat {id} out of the chat list because it is not loaded; it is probably still starting."
            ),
            Err(error) => return Err(error),
        }
    }
    Ok(Json(ListSessionsResponse {
        cursor: Sequence::try_from(snapshot.cursor as u64).map_err(ApiError::invalid)?,
        models: model_catalog(),
        suggested_model: suggested_model.map(str::to_owned),
        projects: snapshot.projects.into_iter().map(project_info).collect(),
        sessions: infos,
        successors: snapshot.successors,
    }))
}
fn project_info(project: boblm_store::Project) -> ProjectInfo {
    ProjectInfo {
        project_id: project.id,
        path: project.path,
        name: project.name,
        created_at: project.created_at,
    }
}
impl From<boblm_store::Error> for ApiError {
    fn from(error: boblm_store::Error) -> Self {
        use boblm_store::Error as E;
        let conflict = |code: &'static str| Self(StatusCode::CONFLICT, code, error.to_string());
        match &error {
            E::ProjectMissing => Self(
                StatusCode::NOT_FOUND,
                "not_found",
                "There is no project with that ID. Reload the list; if the project is gone, add its folder again.".into(),
            ),
            E::ProjectHasChats(_) => conflict("project_in_use"),
            E::ProjectConflict | E::ProjectPathTaken(_) => conflict("project_conflict"),
            E::MessageConflict => conflict("message_conflict"),
            E::QuestionAnswered | E::QuestionConflict => conflict("question_conflict"),
            E::QuestionMissing => Self::invalid(error.to_string()),
            E::ChatDeletion(message) | E::Handoff(message) => Self::invalid(message.clone()),
            E::ArchiveLimit(_) => conflict("archive_limit"),
            E::ReorderInvalid(message) => Self::invalid(message.clone()),
            _ => Self::internal(error),
        }
    }
}
async fn create_directory(bytes: Bytes) -> ApiResult<DirectoryListing> {
    let request: CreateDirectory = body(&bytes)?;
    let listing =
        tokio::task::spawn_blocking(move || crate::directories::create(request.path, request.name))
            .await
            .map_err(|error| ApiError::internal_while("create a folder", error))?
            .map_err(ApiError::invalid)?;
    Ok(Json(listing))
}
async fn list_directories(bytes: Bytes) -> ApiResult<DirectoryListing> {
    let request: ListDirectories = body(&bytes)?;
    let listing = tokio::task::spawn_blocking(move || crate::directories::list(request.path))
        .await
        .map_err(|error| ApiError::internal_while("browse folders", error))?
        .map_err(ApiError::invalid)?;
    Ok(Json(listing))
}
async fn rename_project(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<ProjectInfo> {
    let request: RenameProject = body(&bytes)?;
    let id = boblm_runner::canonical_uuid(&request.project_id)?;
    let store = app.store.clone();
    let project =
        tokio::task::spawn_blocking(move || store.rename_project(&id, request.name.trim()))
            .await
            .map_err(ApiError::internal)??;
    Ok(Json(project_info(project)))
}
async fn add_project(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<ProjectInfo> {
    let request: AddProject = body(&bytes)?;
    let id = boblm_runner::canonical_uuid(&request.project_id)?;
    // One folder, one project: resolve `.`, `..`, doubled and trailing slashes and symlinks,
    // so two spellings of a folder cannot become two projects.
    let typed = request.path.trim();
    let resolved = tokio::fs::canonicalize(typed).await;
    let path = match resolved {
        Ok(path) if path.is_dir() => path.to_string_lossy().into_owned(),
        _ => {
            return Err(ApiError::invalid(format!(
                "{} is not an existing folder on this machine. Check the spelling, or create the folder first.",
                boblm_protocol::client::shown(typed)
            )));
        }
    };
    let name = request
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| boblm_store::default_project_name(&path));
    let store = app.store.clone();
    let (project, _) = tokio::task::spawn_blocking(move || {
        store.add_project(&id, &path, &name, crate::schedule::now_ms())
    })
    .await
    .map_err(ApiError::internal)??;
    Ok(Json(project_info(project)))
}
/// Drag and drop in the sidebar: the new order of the projects, or of one project's chats.
async fn reorder_projects(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<Empty> {
    let request: ReorderProjects = body(&bytes)?;
    let ids = request
        .project_ids
        .iter()
        .map(|id| boblm_runner::canonical_uuid(id).map_err(ApiError::from))
        .collect::<Result<Vec<_>, _>>()?;
    let store = app.store.clone();
    tokio::task::spawn_blocking(move || store.reorder_projects(&ids))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(Empty {}))
}
async fn reorder_chats(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<Empty> {
    let request: ReorderChats = body(&bytes)?;
    let project = boblm_runner::canonical_uuid(&request.project_id)?;
    let store = app.store.clone();
    tokio::task::spawn_blocking(move || store.reorder_sessions(&project, &request.session_ids))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(Empty {}))
}
/// The owner's answer to a credential request. The body carries the secret, so a body that does
/// not parse is reported without quoting any of it.
async fn submit_secret(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<SecretReply> {
    let request: SubmitSecret = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or_else(|| {
            ApiError::invalid(
                "The request body is not what submitSecret expects: a JSON object with requestId and either value (text to save) or cancel: true.",
            )
        })?;
    request.validate().map_err(ApiError::invalid)?;
    let value = match request.cancel {
        Some(true) => None,
        _ => request.value,
    };
    Ok(Json(
        app.submit_secret(&request.request_id, value, crate::schedule::now_ms())
            .await?,
    ))
}
async fn remove_project(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<Empty> {
    let request: RemoveProject = body(&bytes)?;
    let id = boblm_runner::canonical_uuid(&request.project_id)?;
    let store = app.store.clone();
    let project = id.clone();
    let chats = tokio::task::spawn_blocking(move || {
        Ok::<_, boblm_store::Error>(
            store
                .reader()?
                .sessions()?
                .into_iter()
                .filter(|s| s.project_id.as_deref() == Some(project.as_str()))
                .map(|s| (s.id, s.archived))
                .collect::<Vec<_>>(),
        )
    })
    .await
    .map_err(ApiError::internal)??;
    // Nothing is deleted unless every chat is archived, so a refused removal changes nothing.
    let active = chats.iter().filter(|(_, archived)| !archived).count();
    if active > 0 {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "project_in_use",
            format!(
                "This project still has {active} active chat(s), so it cannot be removed. Archive them first, then remove the project."
            ),
        ));
    }
    // Each chat goes through the same deletion as a single archived chat. If one fails, the rest stay
    // and the owner can try again; a chat already deleted does not block the retry.
    for (chat, _) in chats {
        delete_chat(&app, chat).await?;
    }
    let store = app.store.clone();
    // Removing what is already gone succeeds, so a retry after a lost reply is harmless.
    tokio::task::spawn_blocking(move || store.remove_project(&id))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(Empty {}))
}
async fn create_session(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<SessionInfo> {
    let request: CreateSession = body(&bytes)?;
    let agent =
        check_choice(&request.model, request.effort.as_deref()).map_err(ApiError::invalid)?;
    let project_id = boblm_runner::canonical_uuid(&request.project_id)?;
    let mut registry = app.sessions.lock().await;
    registry.check_not_deleting(&request.session_id)?;
    let enabled = app.claude_accounts();
    let (store, id) = (app.store.clone(), request.session_id.clone());
    let session = tokio::task::spawn_blocking(move || -> Result<Session, ApiError> {
        let reader = store.reader()?;
        if let Some(session) = reader.sessions()?.into_iter().find(|s| s.id == id) {
            // The same ID is the same chat, if it is the one this request describes.
            let same = session.project_id.as_deref() == Some(&project_id)
                && session.agent == agent.as_str();
            return if same {
                Ok(session)
            } else {
                Err(ApiError::invalid(format!(
                    "The session ID {} already belongs to a different chat (another project or agent). Use a new ID for a new chat.",
                    boblm_protocol::client::shown(&id)
                )))
            };
        }
        let project = reader.project(&project_id)?.ok_or(boblm_store::Error::ProjectMissing)?;
        if !std::path::Path::new(&project.path).is_dir() {
            return Err(ApiError::invalid(format!(
                "The project folder {} no longer exists, so a chat cannot start there. Restore the folder, or remove the project and add the right one.",
                project.path
            )));
        }
        let account_key = if agent.as_str() == "claude" {
            Some(crate::claude_account::choose_plan(&store, enabled.plan, crate::schedule::now_ms() / 1000).map_err(ApiError::invalid)?)
        } else { None };
        store.create_session_with(boblm_store::NewSession {
            name: &request.name,
            id: &id,
            project_id: &project_id,
            agent: agent.as_str(),
            model: &request.model,
            effort: request.effort.as_deref(),
            speed: None,
            created_at: crate::schedule::now_ms(),
        }, account_key, request.throwaway)?;
        store
            .reader()?
            .sessions()?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| ApiError::internal("the new chat could not be read back"))
    })
    .await
    .map_err(ApiError::internal)??;
    if !registry.running.contains_key(&session.id) {
        registry.running.insert(
            session.id.clone(),
            RunningSession::start(app.store.clone(), &session.id, app.factory.clone()).await?,
        );
    }
    drop(registry);
    Ok(Json(app.info(session).await?))
}
async fn send_message(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<SendMessageResponse> {
    let request: SendMessage = body(&bytes)?;
    let message_id = boblm_runner::canonical_uuid(&request.message_id)?;
    let (id, content, attachments) = (&message_id, &request.content, &request.attachments);
    let (_, _, handle) = app
        .deliver(&request.session_id, |handle| async move {
            handle.send_with_attachments(id, content, attachments).await
        })
        .await?;
    Ok(Json(SendMessageResponse {
        message_id,
        accepted: true,
        status: wire_status(handle.published_status()?)?,
    }))
}
async fn delete_session(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<Empty> {
    let request: SessionRef = body(&bytes)?;
    delete_chat(&app, request.session_id).await?;
    Ok(Json(Empty {}))
}
/// Delete one chat and queue its uploads for cleanup. An already deleted chat is not an error
/// for a caller that holds a receipt, so a retry after a lost reply succeeds.
pub(crate) async fn delete_chat(app: &Arc<App>, session_id: String) -> Result<(), ApiError> {
    delete_chat_unless_active(app, session_id, None)
        .await
        .map(|_| ())
}
/// Delete a chat only if it is still stale at `cutoff` when the deletion is reserved and again
/// inside the deleting transaction (ADR 0057). False, with nothing deleted, when it is not.
pub(crate) async fn delete_chat_if_stale(
    app: &Arc<App>,
    session_id: String,
    cutoff: i64,
) -> Result<bool, ApiError> {
    delete_chat_unless_active(app, session_id, Some(cutoff)).await
}
async fn delete_chat_unless_active(
    app: &Arc<App>,
    session_id: String,
    stale: Option<i64>,
) -> Result<bool, ApiError> {
    let app = app.clone();
    // A disconnected owner or a stopped scheduler cannot abandon reserved runners.
    tokio::spawn(async move { delete_chat_inner(&app, session_id, None, stale).await })
        .await
        .map_err(|error| ApiError::internal_while("confirm chat deletion", error))?
}

pub(crate) async fn delete_chat_by_agent(
    app: &App,
    request_id: String,
    caller: String,
    prefix: String,
) -> Result<boblm_store::AgentDeletionReceipt, ApiError> {
    let store = app.store.clone();
    let receipt = tokio::task::spawn_blocking(move || {
        store.prepare_agent_deletion(&request_id, &caller, &prefix)
    })
    .await
    .map_err(ApiError::internal)??;
    delete_chat_inner(app, receipt.session_id.clone(), Some(&receipt), None).await?;
    Ok(receipt)
}

async fn delete_chat_inner(
    app: &App,
    session_id: String,
    agent: Option<&boblm_store::AgentDeletionReceipt>,
    stale: Option<i64>,
) -> Result<bool, ApiError> {
    let mut registry = loop {
        let registry = app.sessions.lock().await;
        if registry.closing {
            return Err(boblm_runner::Error::Closed.into());
        }
        let Some(deletion) = registry.deleting.get(&session_id) else {
            break registry;
        };
        if agent.is_none() || agent != deletion.agent.as_ref() {
            return Err(ApiError::chat_deleting(&session_id));
        }
        // An identical agent retry waits for the durable receipt, without tying up the registry.
        let mut finished = deletion.finished.clone();
        drop(registry);
        finished
            .wait_for(|done| *done)
            .await
            .map_err(|error| ApiError::internal_while("confirm chat deletion", error))?;
    };
    let store = app.store.clone();
    let id = session_id.clone();
    let checked_agent = agent.cloned();
    let subagents =
        tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
            if let Some(agent) = checked_agent {
                let checked = store.prepare_agent_deletion(
                    &agent.request_id,
                    &agent.caller,
                    &agent.session_id_prefix,
                )?;
                if checked.session_id != id {
                    return Err(ApiError::invalid(
                        "The chat prefix now selects a different chat. Inspect it and use its full ID with a fresh requestId.",
                    ));
                }
            }
            let reader = store.reader()?;
            if reader.session_deleted(&id)? {
                return Ok(None);
            }
            Ok(Some(reader.subagents_of_root(&id)?))
        })
        .await
        .map_err(ApiError::internal)??;
    let already_deleted = subagents.is_none();
    let related = if let Some(subagents) = subagents {
        subagents
    } else {
        // A committed receipt wins over stale registry handles, including cascade members.
        let registered = registry
            .running
            .keys()
            .filter(|id| **id != session_id)
            .cloned()
            .collect::<Vec<_>>();
        let store = app.store.clone();
        tokio::task::spawn_blocking(move || {
            let reader = store.reader()?;
            let mut deleted = Vec::new();
            for id in registered {
                if reader.session_deleted(&id)? {
                    deleted.push(id);
                }
            }
            Ok::<_, boblm_store::Error>(deleted)
        })
        .await
        .map_err(ApiError::internal)??
    };
    let reserved = || related.iter().chain(std::iter::once(&session_id));
    for id in reserved() {
        registry.check_not_deleting(id)?;
    }
    {
        let moves = app
            .claude_moves
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(id) = reserved().find(|id| moves.contains(*id)) {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "chat_moving",
                format!(
                    "Chat {} is being moved to another Claude account. Wait for the move to finish, then delete it.",
                    shown(id)
                ),
            ));
        }
    }
    let (finished, completion) = watch::channel(false);
    let deletion = Arc::new(ChatDeletion {
        agent: agent.cloned(),
        finished: completion,
    });
    let mut runners = BTreeMap::new();
    for id in reserved() {
        registry.deleting.insert(id.clone(), deletion.clone());
        if let Some(runner) = registry.running.remove(id) {
            runners.insert(id.clone(), runner);
        }
    }
    drop(registry);

    let mut deleted = !already_deleted;
    let result = if already_deleted {
        for (_, runner) in std::mem::take(&mut runners) {
            let _ = runner.handle().delete().await;
        }
        Ok(())
    } else {
        // Every refusal for the whole deletion set is raised here, before any agent is stopped
        // or any row is removed, so a refused deletion changes nothing. The set is reserved in
        // the database in the same step: until the deletion ends, no handoff or credential
        // save can start on a chat in it, so these checks stay true for the whole cascade.
        let store = app.store.clone();
        let checked = session_id.clone();
        let proceed = tokio::task::spawn_blocking(move || -> Result<bool, boblm_store::Error> {
            store.reserve_deletion(&checked, crate::schedule::now_ms())?;
            match stale {
                Some(cutoff) => store.reader()?.is_stale(&checked, cutoff),
                None => Ok(true),
            }
        })
        .await
        .map_err(ApiError::internal)
        .and_then(|checked| checked.map_err(ApiError::from));
        let result = match proceed {
            Err(error) => Err(error),
            Ok(false) => {
                deleted = false;
                Ok(())
            }
            Ok(true) => match stale {
                Some(cutoff) => {
                    delete_stale_reserved(app, &session_id, cutoff, &mut runners, &mut deleted)
                        .await
                }
                None => {
                    delete_reserved_chats(app, &session_id, &related, agent, &mut runners).await
                }
            },
        };
        if result.is_err() {
            // Whatever was stopped for the deletion runs again, including the chat itself.
            for id in related.iter().chain(std::iter::once(&session_id)) {
                if let Some(runner) = runners.get(id) {
                    let _ = runner.handle().cancel_prepared_deletion().await;
                }
            }
        }
        if result.is_err() || !deleted {
            let store = app.store.clone();
            let id = session_id.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || store.release_deletion(&id))
                .await
                .map_err(ApiError::internal)
                .and_then(|released| released.map_err(ApiError::from))
            {
                eprintln!(
                    "A deletion that did not happen could not release its reservation: {error}. Handoffs and credential saves on the chat wait until it expires.",
                    error = boblm_protocol::client::cause(&error)
                );
            }
        }
        result
    };

    let mut registry = app.sessions.lock().await;
    registry.running.append(&mut runners);
    for id in reserved() {
        registry.deleting.remove(id);
    }
    finished.send_replace(true);
    drop(registry);
    result?;
    app.remove_deleted_uploads().await?;
    Ok(deleted)
}

/// Delete one stale chat. The runner checks, before it stops anything, that the chat holds no
/// input, turn or job and has had no activity since `cutoff`; the deleting transaction checks
/// again as a backstop. If either refuses, nothing is deleted (`deleted` stays false) and the
/// agent is free to run again, with any input that arrived still deliverable.
async fn delete_stale_reserved(
    app: &App,
    session_id: &str,
    cutoff: i64,
    runners: &mut BTreeMap<String, RunningSession>,
    deleted: &mut bool,
) -> Result<(), ApiError> {
    let mut prepared = false;
    if let Some(session) = runners.get(session_id) {
        if !session.handle().prepare_delete_if_stale(cutoff).await? {
            *deleted = false;
            return Ok(());
        }
        prepared = true;
    }
    let store = app.store.clone();
    let id = session_id.to_owned();
    let removed = tokio::task::spawn_blocking(move || store.delete_session_if_stale(&id, cutoff))
        .await
        .map_err(ApiError::internal)
        .and_then(|removed| removed.map_err(ApiError::from));
    if !matches!(removed, Ok(true)) {
        *deleted = false;
        if prepared && let Some(session) = runners.get(session_id) {
            let _ = session.handle().cancel_prepared_deletion().await;
        }
        return removed.map(|_| ());
    }
    if let Some(session) = runners.remove(session_id)
        && let Err(error) = session.handle().delete().await
    {
        eprintln!(
            "session={session_id}: The chat was deleted after its agent stopped, but its runner did not confirm exit: {error}. Check its runner service.",
            error = boblm_protocol::client::cause(&error)
        );
    }
    Ok(())
}

/// Renew the deletion reservation on a chat and its subagents, repeating the refusal checks, so
/// the mark cannot expire between the first check and the last stop.
async fn renew_reservation(app: &App, session_id: &str) -> Result<(), ApiError> {
    let store = app.store.clone();
    let id = session_id.to_owned();
    tokio::task::spawn_blocking(move || store.reserve_deletion(&id, crate::schedule::now_ms()))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::from)
}
async fn delete_reserved_chats(
    app: &App,
    session_id: &str,
    subagents: &[String],
    agent: Option<&boblm_store::AgentDeletionReceipt>,
    runners: &mut BTreeMap<String, RunningSession>,
) -> Result<(), ApiError> {
    // Agent deletion commits its guards and cascade atomically. Keep the owner
    // command sequence compatible with runners from earlier releases. A long cascade must not
    // outlive its reservation, so each stop renews it (and repeats the whole-set check) first.
    for subagent in subagents {
        if let Some(session) = runners.get(subagent) {
            renew_reservation(app, session_id).await?;
            if agent.is_some() {
                session.handle().prepare_delete().await?;
            } else {
                session.handle().delete().await?;
                runners.remove(subagent);
            }
        }
    }
    if let Some(session) = runners.get(session_id) {
        renew_reservation(app, session_id).await?;
        if let Some(agent) = agent {
            session
                .handle()
                .delete_by_agent(&agent.request_id, &agent.caller, &agent.session_id_prefix)
                .await?;
        } else {
            session.handle().delete().await?;
        }
        runners.remove(session_id);
        for subagent in subagents {
            if let Some(session) = runners.remove(subagent)
                && let Err(error) = session.handle().delete().await
            {
                eprintln!(
                    "session={subagent}: The chat was deleted after its agent stopped, but its runner did not confirm exit: {error}. Check its runner service.",
                    error = boblm_protocol::client::cause(&error)
                );
            }
        }
    } else {
        let store = app.store.clone();
        let id = session_id.to_owned();
        let deleted = tokio::task::spawn_blocking(move || store.reader()?.session_deleted(&id))
            .await
            .map_err(ApiError::internal)??;
        if !deleted {
            return Err(ApiError(
                StatusCode::NOT_FOUND,
                "not_found",
                "This chat does not exist. Reload the chat list.".into(),
            ));
        }
    }
    Ok(())
}
async fn rename_session(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<CommandResponse> {
    let request: RenameSession = body(&bytes)?;
    let handle = app.handle(&request.session_id).await?;
    handle.rename(&request.name).await?;
    Ok(Json(CommandResponse {
        status: wire_status(handle.status().await?)?,
    }))
}
async fn set_model(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<CommandResponse> {
    let request: SetModel = body(&bytes)?;
    let handle = app.handle(&request.session_id).await?;
    handle
        .set_model(
            &request.model,
            request.effort.as_deref(),
            request.speed.as_deref(),
        )
        .await?;
    Ok(Json(CommandResponse {
        status: wire_status(handle.status().await?)?,
    }))
}
async fn keep_chat(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<Empty> {
    let request: KeepChat = body(&bytes)?;
    let store = app.store.clone();
    let now = crate::schedule::now_ms();
    let session = tokio::task::spawn_blocking(move || {
        let session = store.reader()?.session(&request.session_id)?;
        // Keeping or unkeeping a chat already in that state is not an error, so a retry succeeds.
        if let Some(session) = &session
            && session.parent_session_id.is_none()
            && session.root_session_id.is_none()
        {
            store.set_kept(&session.id, request.kept, now)?;
        }
        Ok::<_, boblm_store::Error>(session)
    })
    .await
    .map_err(ApiError::internal)??;
    let Some(session) = session else {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "not_found",
            "This chat does not exist. Reload the chat list.".into(),
        ));
    };
    if session.parent_session_id.is_some() || session.root_session_id.is_some() {
        return Err(ApiError::invalid(format!(
            "Only top-level chats can be kept. A subagent is deleted after {} hours of inactivity.",
            boblm_tuning::STALE_SUBAGENT_AGE.as_secs() / 3600
        )));
    }
    Ok(Json(Empty {}))
}
async fn set_idle_nudge(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<Empty> {
    let request: SetIdleNudge = body(&bytes)?;
    let store = app.store.clone();
    let updated = tokio::task::spawn_blocking(move || {
        store.set_idle_nudge_enabled(&request.session_id, request.enabled)
    })
    .await
    .map_err(ApiError::internal)??;
    if !updated {
        return Err(ApiError::invalid(
            "Idle nudges are only available for root chats. Open the parent chat to change its preference.",
        ));
    }
    Ok(Json(Empty {}))
}
async fn retry_message(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<CommandResponse> {
    let request: RetryMessage = body(&bytes)?;
    let message_id = &request.message_id;
    let (_, _, handle) = app
        .deliver(&request.session_id, |handle| async move {
            handle.retry(message_id).await
        })
        .await?;
    Ok(Json(CommandResponse {
        status: wire_status(handle.status().await?)?,
    }))
}
macro_rules! session_command {
    ($name:ident,$method:ident $(,$arg:expr)?)=>{
        async fn $name(State(app):State<Arc<App>>,bytes:Bytes)->ApiResult<CommandResponse> {
            let request:SessionRef=body(&bytes)?;let handle=app.handle(&request.session_id).await?;
            handle.$method($($arg)?).await?;Ok(Json(CommandResponse{status:wire_status(handle.status().await?)?}))
        }
    }
}
session_command!(stop_session, stop);
async fn archive_session(State(app): State<Arc<App>>, bytes: Bytes) -> ApiResult<CommandResponse> {
    let request: SessionRef = body(&bytes)?;
    if let ArchiveOutcome::Deleted(status) = app.archive_cascade(&request.session_id, true).await? {
        // The chat is gone, so there is no live status to read. Report what it last was,
        // archived; the list stream's deletion event removes it from every browser.
        return Ok(Json(CommandResponse { status: *status }));
    }
    let handle = app.delivery_handle(&request.session_id).await?;
    Ok(Json(CommandResponse {
        status: wire_status(handle.status().await?)?,
    }))
}
session_command!(reopen_session, archive, false);
session_command!(resume_session, resume);
async fn session_events(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let after = crate::sse::last_event_id(&headers)
        .map_err(|_| ApiError::invalid("Invalid Last-Event-ID"))?;
    let handle = app.handle(&id).await?;
    let stream = crate::sse::event_stream(handle, id, after);
    Ok(axum::response::Sse::new(stream)
        .keep_alive(
            axum::response::sse::KeepAlive::new()
                .interval(boblm_tuning::SSE_KEEP_ALIVE)
                .text("keep-alive"),
        )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_internal_error_names_the_action_and_the_cause_without_debug_output() {
        let error = ApiError::internal_while("save the upload", "No space left on device");
        assert_eq!(error.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.1, "internal");
        let message = error.to_string();
        assert!(
            message.contains("could not save the upload: No space left on device"),
            "{message}"
        );
        assert!(message.contains("fault on the server"), "{message}");
        assert!(
            !message.contains("ApiError(") && !message.contains("backtrace"),
            "{message}"
        );
    }

    #[test]
    fn wrapping_an_error_that_is_already_a_sentence_does_not_double_its_period() {
        let inner = ApiError::invalid("That message ID was already used.");
        let message = ApiError::internal_while("check the chat", inner).to_string();
        assert!(!message.contains(".."), "{message}");
        assert!(
            message.contains("already used. This is a fault on the server"),
            "{message}"
        );
    }
}
