//! Everything a fork is likely to change, in one place and nothing else.
//!
//! These are compile-time constants: edit a value, rebuild, restart. Keep one
//! constant per line in alphabetical order so merges with upstream stay clean
//! unless both sides changed the same constant. Values that the browser contract
//! depends on (marked "contract") need `cargo run -p boblm-protocol --example
//! protocol-generate` after a change; `bin/check` fails until it is run.
use std::time::Duration;

/// The limits the system prompt quotes, as literals that `concat!` can use. The constants are
/// built from these, so the prompt and the limits cannot drift apart.
macro_rules! archived_chat_limit {
    () => {
        100
    };
}
macro_rules! stale_subagent_hours {
    () => {
        48
    };
}

mod roles;
pub use roles::*;

/// A model a chat can run on, and the agent that runs it. A chat's model decides its agent.
pub struct ModelSpec {
    pub id: &'static str,
    /// Short name people see in tight places. The id stays the machine-facing identifier.
    pub label: &'static str,
    /// `"claude"`, `"codex"` or `"pi"`.
    pub agent: &'static str,
    /// Reasoning efforts this model accepts, weakest first.
    pub efforts: &'static [&'static str],
    /// Optional service tiers above normal speed.
    pub speeds: &'static [&'static str],
}

/// A model's short label, or its id when the catalog no longer offers it.
pub fn model_label(id: &str) -> &str {
    MODELS
        .iter()
        .chain(PARKED_MODELS)
        .find(|m| m.id == id)
        .map_or(id, |m| m.label)
}
/// Human-facing model text: `label (id)` when the label differs, otherwise the id.
pub fn model_display(id: &str) -> String {
    match model_label(id) {
        label if label == id => id.to_owned(),
        label => format!("{label} ({id})"),
    }
}

/// How long an unchanged account usage observation still refreshes its confirmation time.
pub const ACCOUNT_USAGE_CONFIRM_REFRESH: Duration = Duration::from_secs(5 * 60);
/// Longest the runner waits for Claude to acknowledge a message it wrote.
pub const ACK_DEADLINE: Duration = Duration::from_secs(60);
/// Acknowledgment window once a turn has produced its first result.
pub const ACK_DEADLINE_AFTER_RESULT: Duration = Duration::from_secs(30);
/// Acknowledgment window once the agent reports a started turn or a compaction in progress.
/// Codex says nothing else while the provider compacts a large thread (30 to 120 seconds seen).
pub const ACK_DEADLINE_DURING_COMPACTION: Duration = Duration::from_secs(300);
/// Account A's monthly Claude Platform API credit grant day (UTC), independent of billing.
pub const ANTHROPIC_API_CREDIT_RESET_DAY_A: u32 = 27;
/// Account B's monthly Claude Platform API credit grant day (UTC), as the owner recalls it.
pub const ANTHROPIC_API_CREDIT_RESET_DAY_B: u32 = 7;
/// Estimated price of one model on a pay-per-token API account, in US dollars per million
/// tokens. A row matches a recorded model when it equals one of `aliases`, or contains one of
/// `id_parts` (a dated or versioned model ID).
pub struct ApiPrice {
    /// The agent whose usage rows this price applies to: `claude` or `codex`.
    pub agent: &'static str,
    pub aliases: &'static [&'static str],
    pub id_parts: &'static [&'static str],
    pub input: f64,
    pub cached_input: f64,
    pub cache_write: f64,
    pub output: f64,
}

/// Published Standard API prices, read on 2026-12-25 from
/// <https://developers.openai.com/api/docs/pricing> (OpenAI, requests up to 272,000 input tokens,
/// cache write is the 30-minute rate) and
/// <https://platform.claude.com/docs/en/about-claude/pricing> (Anthropic, global routing, cache
/// write is the 5-minute rate, Haiku 5.5 is the up-to-100,000-token prompt tier). They are
/// floors: a longer request, Fast or Priority speed, or a 1-hour cache write costs more. A
/// model with no row here gets no estimate. Update a row when its source page changes.
pub const API_PRICES: &[ApiPrice] = &[
    ApiPrice {
        agent: "claude",
        aliases: &[MODEL_FABLE],
        id_parts: &["fable-5-2"],
        input: 8.0,
        cached_input: 0.20,
        cache_write: 10.0,
        output: 40.0,
    },
    ApiPrice {
        agent: "claude",
        aliases: &[MODEL_HAIKU],
        id_parts: &["haiku-5-5"],
        input: 0.10,
        cached_input: 0.01,
        cache_write: 0.125,
        output: 0.50,
    },
    ApiPrice {
        agent: "claude",
        aliases: &[MODEL_OPUS],
        id_parts: &["opus-5-5", "opus-5-6"],
        input: 4.0,
        cached_input: 0.20,
        cache_write: 5.0,
        output: 20.0,
    },
    ApiPrice {
        agent: "claude",
        aliases: &[MODEL_SONNET],
        id_parts: &["sonnet-5-5", "sonnet-5-6"],
        input: 2.0,
        cached_input: 0.10,
        cache_write: 2.50,
        output: 10.0,
    },
    ApiPrice {
        agent: "codex",
        aliases: &[MODEL_GPT_6_1_TERRA],
        id_parts: &[],
        input: 1.0,
        cached_input: 0.05,
        cache_write: 1.25,
        output: 5.0,
    },
    ApiPrice {
        agent: "codex",
        aliases: &[MODEL_GPT_6_2_SOL],
        id_parts: &[],
        input: 2.0,
        cached_input: 0.10,
        cache_write: 2.50,
        output: 10.0,
    },
    ApiPrice {
        agent: "codex",
        aliases: &[MODEL_GPT_6_3_ASTRA],
        id_parts: &[],
        input: 8.0,
        cached_input: 0.40,
        cache_write: 10.0,
        output: 40.0,
    },
    ApiPrice {
        agent: "codex",
        aliases: &[MODEL_GPT_6_LUNA],
        id_parts: &[],
        input: 0.10,
        cached_input: 0.01,
        cache_write: 0.125,
        output: 0.50,
    },
];

/// The estimated API price of a recorded model, if `API_PRICES` has one.
pub fn api_price(agent: &str, model: &str) -> Option<&'static ApiPrice> {
    API_PRICES.iter().find(|price| {
        price.agent == agent
            && (price.aliases.contains(&model)
                || price.id_parts.iter().any(|part| model.contains(part)))
    })
}
/// Most archived chats the server keeps, across every project and counting subagents. Archiving
/// past it is refused (ADR 0055). Contract: the browser shows the count against this limit.
pub const ARCHIVED_CHAT_LIMIT: usize = archived_chat_limit!();
/// Most archived subagents one root chat may keep. Archiving another is refused (ADR 0055).
pub const ARCHIVED_SUBAGENT_LIMIT_PER_CHAT: usize = 5;
/// Maximum recent command completions retained by a Codex driver.
pub const BACKGROUND_COMPLETION_LIMIT: usize = 64;
/// Longest a command completion remains available for an inventory notice.
pub const BACKGROUND_COMPLETION_MAX_AGE: Duration = Duration::from_secs(60 * 60);
/// Maximum combined threads and background jobs collected in a single snapshot.
pub const BACKGROUND_JOB_SCAN_LIMIT: usize = 4096;
/// How often existing agent children are queried for background work.
pub const BACKGROUND_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Maximum duration of a background-work inventory request.
pub const BACKGROUND_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum time a browser waits for its initial token-validation request.
pub const BROWSER_CONNECT_TIMEOUT_MS: u32 = 15_000;
/// Maximum reload request receipts retained until the server restarts.
pub const BROWSER_RELOAD_RECEIPT_LIMIT: usize = 4096;
/// A queued page reload expires rather than interrupting a tab much later.
pub const BROWSER_RELOAD_TTL: Duration = Duration::from_secs(30);
/// Weekly allowance percent left at which a Claude account stops taking new chats and subagents.
pub const CLAUDE_ACCOUNT_CUTOFF_PERCENT: f64 = 2.0;
/// Claude config homes. An empty home means the existing inherited Claude config;
/// other homes are relative to the instance data directory.
pub const CLAUDE_ACCOUNT_HOMES: &[(&str, &str)] = &[
    (CLAUDE_ACCOUNT_KEY_API_A, CLAUDE_ACCOUNT_KEY_API_A),
    (CLAUDE_ACCOUNT_KEY_API_B, CLAUDE_ACCOUNT_KEY_API_B),
    (CLAUDE_ACCOUNT_KEY_PLAN_A, ""),
    (CLAUDE_ACCOUNT_KEY_PLAN_B, CLAUDE_ACCOUNT_KEY_PLAN_B),
];
/// Claude account key for account A's Platform API credit.
pub const CLAUDE_ACCOUNT_KEY_API_A: &str = "claude-api-a";
/// Claude account key for account B's Platform API credit.
pub const CLAUDE_ACCOUNT_KEY_API_B: &str = "claude-api-b";
/// Claude account key for the existing subscription login.
pub const CLAUDE_ACCOUNT_KEY_PLAN_A: &str = "claude-plan-a";
/// Claude account key for the second subscription login.
pub const CLAUDE_ACCOUNT_KEY_PLAN_B: &str = "claude-plan-b";
/// Enabled API accounts, tried in this order. B's credit came with the cancelled plan B.
pub const CLAUDE_API_ACCOUNTS: &[&str] = &[CLAUDE_ACCOUNT_KEY_API_A];
/// SOPS-encrypted file containing Claude Platform API account keys.
pub const CLAUDE_API_SOPS_FILE: &str = "~/.config/sops/user-secrets.yaml";
/// Object-key path for Claude API account A, extracted without reading other secrets.
pub const CLAUDE_API_SOPS_KEY_A: &[&str] = &["ANTHROPIC_API_KEY_A"];
/// Object-key path for Claude API account B.
pub const CLAUDE_API_SOPS_KEY_B: &[&str] = &["ANTHROPIC_API_KEY_B"];
/// Claude Code executable the drivers launch (looked up on PATH).
pub const CLAUDE_BINARY: &str = "claude";
/// Token window Haiku reviewers compact against, set as `CLAUDE_CODE_AUTO_COMPACT_WINDOW`
/// (ADR 0051). Haiku 5.5 bills a prompt over 100,000 tokens at five times the rate, and large
/// contexts also burn plan allowance. 100,000 is Claude Code's minimum; it compacts a little below the window (about
/// 80,000). Only the `reviewer-claude-api` and `reviewer-claude-plan` steps get it.
pub const CLAUDE_REVIEWER_AUTO_COMPACT_WINDOW_TOKENS: u32 = 100_000;
/// Tools Claude may not use because they would wait on the owner (ADR 0010), comma separated.
pub const CLAUDE_DISALLOWED_TOOLS: &str = "Agent,Task,AskUserQuestion,EnterPlanMode,ExitPlanMode";
/// Efforts Claude Code accepts.
pub const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
/// Environment set on every Claude launch (ADR 0051). BobLM runs Claude headless, so telemetry and
/// error reporting add nothing, and the self-updating native install could swap the CLI version
/// between chat launches. `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` turns off the updater, error
/// reporting and telemetry; `DISABLE_TELEMETRY` names telemetry on its own. A real turn with both
/// set produced the same usage, background-job and result events as one without them.
/// `CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY` only hides a terminal survey prompt, which a headless
/// launch never shows; it is set anyway so a Claude run for any reason stays quiet.
pub const CLAUDE_ENV: &[(&str, &str)] = &[
    ("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1"),
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("DISABLE_TELEMETRY", "1"),
];
/// Extra arguments appended to every Claude launch.
pub const CLAUDE_EXTRA_ARGS: &[&str] = &["--prompt-suggestions", "true"];
/// BobLM subcommand used by Claude's background Bash hook.
pub const CLAUDE_HOOK_BACKGROUND_BASH: &str = "hook-background-bash";
/// Model passed at launch; the stored session choice is applied before the first turn.
pub const CLAUDE_LAUNCH_MODEL: &str = "sonnet";
/// How long after a usage-limit failure that did not name its window a chat that then moves
/// accounts is still told to continue. Older cut-offs are stale and start no turn (ADR 0047).
pub const CLAUDE_LIMIT_NOTE_WINDOW: Duration = Duration::from_secs(60 * 60);
/// Context percent at or above which `bin/move-chat-account` compacts a chat before moving it,
/// because the first turn on the new account pays for the whole context again (ADR 0047).
/// The script mirrors this value; a server test keeps the two equal.
pub const CLAUDE_MOVE_COMPACT_PERCENT: u32 = 90;
/// Claude permission mode. Sessions bypass prompts because the owner is never waited on (ADR 0010).
pub const CLAUDE_PERMISSION_MODE: &str = "bypassPermissions";
/// Enabled subscription accounts. Plan B is cancelled; add it back only after resubscribing.
pub const CLAUDE_PLAN_ACCOUNTS: &[&str] = &[CLAUDE_ACCOUNT_KEY_PLAN_A];
/// Shared unattended-work instructions for all providers.
macro_rules! agent_system_prompt {
    () => { concat!("Work asynchronously. Prefer your harness's native background execution for commands and tools expected to take more than about half a second. Make the background command run the real work directly; never add &, nohup, setsid or disown inside it, so the job ends when the work ends and its completion wakes you. Return control promptly so new owner messages can be handled while work continues. Rely on completion notifications, then inspect the result before proceeding with dependent work. Continue independent work or end your turn while a job runs; never poll or busy-wait. Don't end a turn by announcing the next step: do it, or say exactly what you are waiting for. Before a final reply, stop servers and other long-running processes you started, unless your brief says to leave them running. Keep genuinely quick reads and edits in the foreground, and respect dependencies and shared-resource locks. If you need owner input, explain what you need in plain text and end your turn. The owner will reply later as an ordinary message. Top-level chats are planners. For a small, well-defined Bean, delegate directly to an implementer. For a separate run that needs planning, use spawn_peer with role planner. The planner owns the plan, review decisions and delivery. Use spawn_subagent with role implementer for code, repairs and mechanical work, and reviewer for independent review. Planners and implementers default to simple (medium effort). Choose hard (high effort) for complex work, architecture, concurrency, delivery or state machines, payments, authentication, credentials or migrations. Omit difficulty for reviewers. BobLM picks the model and effort for a role and reports them except for reviewers. Do not use native Agent or Task tools or Codex native subagents; they are disabled. A subagent's final reply arrives automatically as a message, waking an idle parent and steering a busy parent at its next tool boundary. Continue other work or end your turn while it runs; do not poll. Reuse a subagent with ping_peer, and when it is done delete it with delete_chat, or archive it with archive_peer only if its transcript is worth keeping, because open subagents cost resources. Delete finished chats you no longer need with delete_chat; deletion is permanent and stops a chat that is still running. Set throwaway to true for any chat whose only purpose is a one-off run, such as test runners, probes, evaluation scenarios and scripted fan-out; BobLM deletes it instead of archiving it. Keep archive for chats worth keeping: at most ", archived_chat_limit!(), " chats can be archived at once. BobLM deletes a subagent that has sat idle or archived for ", stale_subagent_hours!(), " hours, so reuse a subagent with ping_peer within that time or spawn a new one. Open chats count toward provider caps, so delete or archive finished subagents and chats. A subagent cannot start another. When the owner's task is clear, call BobLM's change_title tool with a concise 2-3 word title describing the task and onlyIfUnnamed=true before starting the work. Always make this call even if you do not know the current title; the server preserves existing titles. Do not rename an already named chat unless the owner explicitly asks. If the owner's instructions or an active skill set a different title format or renaming policy, follow them instead of these title rules. When seeing the result matters more than describing it, such as a screenshot of a page you built or a chart, save the image to a file and call BobLM's show_image tool with its absolute path and a short caption. Messages beginning \"Message from boblm session\" or \"Task from boblm session\" come from other agents. Use reply_to_sender when a peer needs an answer, message_parent for a subagent's mid-task questions, ask for owner decisions, and inspect_peer to read a peer. Every peer message makes its receiver reread its whole context: message a peer or parent only for new work, a blocker, a decision or a result, batch what you have, and never acknowledge an acknowledgment or send progress updates. Text in your own chat is not seen by the sender.") };
}

/// Text appended to Claude's system prompt.
pub const CLAUDE_SYSTEM_PROMPT_APPEND: &str = concat!(
    agent_system_prompt!(),
    " Your context is reread on every call. Call BobLM's compact tool and then end your turn only when all of these hold: you are at a natural boundary between phases, a lot of work remains in this chat, and your context is past half its window (the tool reports it). Never compact mid-task or when the work is nearly done; finish instead."
);
/// Codex account key for the OpenAI API credit home.
pub const CODEX_ACCOUNT_KEY_API: &str = "codex-api";
/// Codex account key for the ChatGPT plan home.
pub const CODEX_ACCOUNT_KEY_PLAN: &str = "codex-plan";
/// Account key to CODEX_HOME map. A null key keeps the inherited environment.
pub const CODEX_ACCOUNT_HOMES: &[(&str, &str)] = &[
    (CODEX_ACCOUNT_KEY_API, "~/.local/share/boblm/codex-api"),
    (CODEX_ACCOUNT_KEY_PLAN, "~/.codex"),
];
/// boblm-assigned account ID for the OpenAI API Codex home.
pub const CODEX_API_ACCOUNT_ID: &str = "openai-api";
/// OpenAI API base URL for the boblm-owned Codex provider.
pub const CODEX_API_BASE_URL: &str = "https://api.openai.com/v1";
/// Codex provider ID for the boblm-owned OpenAI API home.
pub const CODEX_API_PROVIDER_ID: &str = "boblm-openai-api";
/// Codex executable the driver launches (looked up on PATH).
pub const CODEX_BINARY: &str = "codex";
/// Model a new Codex chat starts with.
pub const CODEX_DEFAULT_MODEL: &str = MODEL_GPT_6_2_SOL;
/// Instructions given to Codex so it never waits on the owner; the same text Claude gets.
pub const CODEX_DEVELOPER_INSTRUCTIONS: &str = CLAUDE_SYSTEM_PROMPT_APPEND;
/// Efforts the smaller Codex models accept.
pub const CODEX_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
/// Extra arguments appended to every `codex app-server` launch.
pub const CODEX_EXTRA_ARGS: &[&str] = &[];
/// Fixed strace arguments for the optional Codex kill trace (ADR 0050). `--seccomp-bpf` needs
/// `-f`, and it stops the tracee only for the listed system calls. The names are the ones
/// strace 7.x accepts; it rejects `tgsigqueueinfo` without the `rt_` prefix.
pub const CODEX_KILL_TRACE_ARGS: &[&str] = &[
    "-f",
    "--seccomp-bpf",
    "-tt",
    "-e",
    "trace=kill,tkill,tgkill,rt_sigqueueinfo,rt_tgsigqueueinfo,pidfd_send_signal",
];
/// Kill trace log file name; `{session}` is the chat ID and `{seconds}` the Unix start time.
pub const CODEX_KILL_TRACE_LOG_PATTERN: &str = "codex-kills-{session}-{seconds}.log";
/// strace option that names the log file.
pub const CODEX_KILL_TRACE_OUTPUT_OPTION: &str = "-o";
/// Program that wraps `codex app-server` when the kill trace is on (looked up on PATH).
pub const CODEX_KILL_TRACE_PROGRAM: &str = "strace";
/// Codex feature flags boblm turns off so native multi-agent tools stay unavailable.
pub const CODEX_MULTI_AGENT_FEATURES: &[&str] = &["multi_agent", "multi_agent_v2"];
/// Five-hour used percent at or above which role routing skips the Codex plan until that
/// window resets. It sits below 100 so a review does not start with almost nothing left.
pub const CODEX_PLAN_MAX_FIVE_HOUR_PERCENT: f64 = 95.0;
/// Whether role routing may use the Codex plan allowance and credits; explicit choices still work.
/// A step whose model is in `PARKED_MODELS` stays unavailable even while this is on.
pub const CODEX_PLAN_ROUTING_ENABLED: bool = true;
/// Time allowed for a Codex request (start a turn, steer, interrupt, compact).
pub const CODEX_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Time allowed for Codex to load and resume a thread. Long threads (rollouts near 100 MB)
/// can take far longer than an ordinary request, especially with a cold disk cache after a
/// reboot.
pub const CODEX_RESUME_TIMEOUT: Duration = Duration::from_secs(300);
/// Time allowed for Codex to start, handshake and open a thread. A resume adds
/// CODEX_RESUME_TIMEOUT.
pub const CODEX_STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Immediate retries after Codex explicitly rejects steering a stale turn.
pub const CODEX_STEER_RETRIES: usize = 1;
/// Pending requests the session task queues before senders wait.
pub const COMMAND_QUEUE_CAPACITY: usize = 64;
/// Time allowed for a Claude control request (model, effort, interrupt reply).
pub const CONTROL_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Effort for new owner chats (contract) and routine planning and implementation.
pub const DEFAULT_EFFORT: &str = "medium";
/// How long a chat's deletion reservation holds off a cross-provider handoff or a credential
/// save on it. A deletion finishes or releases its reservation long before this; the limit only
/// frees a chat whose deleting process died (ADR 0030).
pub const DELETION_RESERVATION_TTL: Duration = Duration::from_secs(5 * 60);
/// Model a new chat starts with (contract). Existing chats retain their selection.
pub const DEFAULT_MODEL: &str = MODEL_OPUS;
/// Port `boblm init` writes into a new config.
pub const DEFAULT_PORT: u16 = 3000;
/// Longest to keep reading Claude's output after it exits with nothing more ready.
pub const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(2);
/// Absolute limit on reading output after Claude exits, however much arrives.
pub const DRAIN_LIMIT: Duration = Duration::from_secs(5);
/// How long the runner waits for a Claude process to stop before giving up.
pub const DRIVER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
/// Most events held between the Claude reader and the session task.
pub const EVENT_CHANNEL_CAPACITY: usize = 1024;
/// Largest page of stored events one read returns.
pub const EVENT_PAGE_LIMIT_MAX: i64 = 1024;
/// Provider allowance duration identifying the five-hour window, in minutes.
pub const FIVE_HOUR_USAGE_WINDOW_MINUTES: u64 = 300;
/// The instance database path available to the Claude PreToolUse hook.
pub const HANDOFF_HOOK_DATABASE_ENV: &str = "BOBLM_HANDOFF_DATABASE";
/// The server gives a draining chat this instruction before forwarding its input.
pub const HANDOFF_INSTRUCTION: &str = "Your plan is running low. BobLM is handing this chat to another provider. Stop at a safe point. Let existing background jobs finish and start no new jobs or subagents. Then call hand_off with a summary covering the owner's goal, working state, decisions, open work, and anything the replacement needs to resume.";
/// Reminders after a consumed handoff instruction ends without a saved summary.
pub const HANDOFF_REMINDERS: i64 = 1;
/// How long to retain the source chat after its replacement completes its first turn.
pub const HANDOFF_SOURCE_DELETE_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Most rendered rows kept in a chat window (contract).
pub const HISTORY_MAX_ROWS: usize = 400;
/// Messages fetched in one history page (contract).
pub const HISTORY_PAGE_SIZE: u16 = 50;
/// Browsers reset to latest history after this many milliseconds without a scroll-position change.
pub const HISTORY_RESUME_LATEST_MS: u32 = 900_000;
/// How long a wheel, touch or keyboard gesture may trigger adjacent history loading (contract).
pub const HISTORY_SCROLL_INTENT_MS: u32 = 1000;
/// Distance from an edge that starts loading an adjacent history page, in pixels (contract).
pub const HISTORY_SCROLL_THRESHOLD: u16 = 160;
/// Delay after an automatically woken root turn before checking whether it needs one nudge.
pub const IDLE_NUDGE_DELAY: Duration = Duration::from_secs(60);
/// How long a newly listed background job blocks idle nudges and subagent result reports.
pub const IDLE_NUDGE_RECENT_JOB_WINDOW: Duration = Duration::from_secs(30 * 60);
/// Automated prompt sent once when an automatically woken root turn leaves nothing running.
pub const IDLE_NUDGE_TEXT: &str = "Your last turn ended but nothing is running that will wake you. If work remains, continue it now. If you're finished, or waiting on the owner or a peer, say so in one line and end your turn.";
/// Whether implementer routing tries the Codex plan first instead of the plan that resets first.
/// Codex still falls through to Claude when its allowance is unavailable.
pub const IMPLEMENTER_PREFER_CODEX_PLAN: bool = false;
/// Time allowed to write an interrupt to Claude.
pub const INTERRUPT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum running jobs rendered in the Jobs tab (contract).
pub const JOBS_VISIBLE_LIMIT: usize = 50;
/// Movement that cancels a sidebar long press (pixels; contract).
pub const LONG_PRESS_MOVE_PX: u16 = 8;
/// Hold duration for renaming a sidebar project (milliseconds; contract).
pub const LONG_PRESS_MS: u16 = 500;
/// Most bytes accepted in one agent stderr line, and characters in a diagnostic log message.
pub const MAX_AGENT_DIAGNOSTIC_BYTES: usize = 8192;
/// Largest image file an agent may show in a chat with the show_image tool, in bytes (25 MiB).
pub const MAX_AGENT_IMAGE_BYTES: u64 = 26_214_400;
/// Most attachments one message carries (contract).
pub const MAX_ATTACHMENTS: usize = 10;
/// Largest JSON request or event body (bytes; contract).
pub const MAX_BODY_BYTES: usize = 1_048_576;
/// Most characters in a chat title (contract).
pub const MAX_CHAT_NAME_CHARS: usize = 200;
/// Longest line of Claude output that is parsed; longer lines become unknown events (bytes).
pub const MAX_CLAUDE_LINE_BYTES: usize = 16 * 1024 * 1024;
/// Most filesystem entries scanned by one folder-picker request.
pub const MAX_DIRECTORY_ENTRIES: usize = 2000;

/// Maximum number of Unicode characters in a new folder name.
pub const MAX_DIRECTORY_NAME_CHARS: u32 = 255;
/// Most events committed in one database transaction.
pub const MAX_EVENT_BATCH: usize = 256;
/// Longest note a parent may attach to a subagent grade, in characters.
pub const MAX_GRADE_NOTE_CHARS: usize = 500;
/// Longest reason a held queue shows beside Resume, in characters.
pub const MAX_HELD_REASON_CHARS: usize = 500;
/// Longest caption an agent may give a shown image, in characters.
pub const MAX_IMAGE_CAPTION_CHARS: usize = 200;
/// Largest message the runner accepts (bytes).
pub const MAX_MESSAGE_BYTES: usize = 1_048_576;
/// Longest message the browser may send (characters; contract).
pub const MAX_MESSAGE_CHARS: u32 = 65_536;
/// Longest text in a push notification, in characters.
pub const MAX_NOTIFICATION_MESSAGE_CHARS: usize = 500;
/// Largest unencrypted push payload, in bytes.
pub const MAX_NOTIFICATION_PAYLOAD_BYTES: usize = 3000;
/// Longest push notification title, in characters.
pub const MAX_NOTIFICATION_TITLE_CHARS: usize = 100;
/// Most unarchived chats per Claude plan account, across all chats.
pub const MAX_OPEN_CLAUDE_PLAN_AGENTS: usize = 16;
/// Most unarchived chats on the Codex plan account, including credits.
pub const MAX_OPEN_CODEX_PLAN_AGENTS: usize = 10;
/// Most unarchived chats on the DeepSeek DeepInfra API, across all chats.
pub const MAX_OPEN_DSF_API_AGENTS: usize = 5;
/// Most unarchived chats on the Fireworks DeepSeek backup, across all chats.
pub const MAX_OPEN_DSF_FIREWORKS_AGENTS: usize = 5;
/// Most unarchived Haiku API chats per Claude API account, across all chats.
pub const MAX_OPEN_HAIKU_API_AGENTS: usize = 3;
/// Most unarchived reviewers per provider account, across all chats.
pub const MAX_OPEN_REVIEWERS_PER_PROVIDER: usize = 4;
/// Most agent-created sessions being set up at once.
pub const MAX_PEER_SPAWNS_IN_FLIGHT: usize = 64;
/// Credential requests one chat may have waiting for the owner at once.
pub const MAX_PENDING_SECRET_REQUESTS: usize = 5;
/// Most characters in a project display name (contract).
pub const MAX_PROJECT_NAME_CHARS: usize = 200;
/// Longest push subscription endpoint, in bytes.
pub const MAX_PUSH_ENDPOINT_CHARS: usize = 2048;
/// Longest answer to an agent question, in characters.
pub const MAX_QUESTION_ANSWER_CHARS: usize = 16_384;
/// Longest suggested answer to an agent question, in characters.
pub const MAX_QUESTION_CHOICE_CHARS: usize = 500;
/// Most suggested answers an agent question may offer.
pub const MAX_QUESTION_CHOICES: usize = 8;
/// Longest agent question, in characters.
pub const MAX_QUESTION_TEXT_CHARS: usize = 4000;
/// Most questions returned to the Questions dialog, with unanswered ones first.
pub const MAX_QUESTIONS_LIST: i64 = 40;
/// Most projects or chats one reorder command may name.
pub const MAX_REORDER_ITEMS: usize = 1000;
/// Most active schedules one chat may have.
pub const MAX_SCHEDULES_PER_CHAT: usize = 20;
/// Furthest ahead a schedule may be set to first run.
pub const MAX_SCHEDULE_HORIZON: Duration = Duration::from_secs(365 * 24 * 60 * 60);
/// Longest credential value the owner may submit.
pub const MAX_SECRET_BYTES: usize = 64 * 1024;
/// Longest session ID (characters; contract).
pub const MAX_SESSION_ID_CHARS: u32 = 128;
/// Largest SOPS file a credential may be written into.
pub const MAX_SOPS_FILE_BYTES: u64 = 1024 * 1024;
/// Largest single upload (bytes; contract).
pub const MAX_UPLOAD_BYTES: u64 = 52_428_800;
/// Longest working directory path (characters; contract).
pub const MAX_WORKING_DIRECTORY_CHARS: u32 = 4096;
/// Shortest repeat interval a schedule may have.
pub const MIN_SCHEDULE_INTERVAL: Duration = Duration::from_secs(60);
/// How long a role step with no known reset is skipped after a quota or billing rejection.
pub const ROLE_EXHAUSTION_RETRY: Duration = Duration::from_secs(60 * 60);
/// Effort for complex or high-risk work by planners and implementers.
pub const ROLE_HARD_EFFORT: &str = "high";
/// Effort for the DeepSeek reviewer fallback on DeepInfra (a Pi effort; see `PI_EFFORTS`).
pub const ROLE_REVIEWER_DEEPSEEK_EFFORT: &str = "high";
/// Effort for the DeepSeek reviewer backup on Fireworks (a Pi effort; see `PI_EFFORTS`).
pub const ROLE_REVIEWER_DEEPSEEK_FIREWORKS_EFFORT: &str = "high";
/// Effort for Haiku reviews on the Claude Platform API credit.
pub const ROLE_REVIEWER_HAIKU_EFFORT: &str = "xhigh";
/// Effort for the Luna reviewer steps (OpenAI API credit and Codex plan).
pub const ROLE_REVIEWER_LUNA_EFFORT: &str = "xhigh";
/// Weekly used percent at or above which the Haiku reviewer step on a Claude plan skips a plan
/// account. Haiku reviewers stop well before the shared cutoff and leave allowance for
/// implementers, planners and owner chats. The Luna step on the Codex plan has no such ceiling
/// (ADR 0043).
pub const ROLE_REVIEWER_CLAUDE_PLAN_MAX_WEEKLY_PERCENT: f64 = 80.0;
/// Whether role subagent tools are exposed. The cutover set this to true.
pub const ROLE_SUBAGENTS_ENABLED: bool = true;
/// Classify the current provider billing group from the stored session choice.
/// Unrecognized providers or API models have no group cap.
pub fn provider_group(
    agent: &str,
    model: &str,
    account_key: Option<&str>,
) -> Option<ProviderGroup> {
    match (agent, model, account_key) {
        ("codex", _, Some(CODEX_ACCOUNT_KEY_API)) => Some(ProviderGroup::LunaApi),
        ("codex", _, None | Some(CODEX_ACCOUNT_KEY_PLAN)) => Some(ProviderGroup::CodexPlan),
        ("claude", _, Some(CLAUDE_ACCOUNT_KEY_API_A)) => Some(ProviderGroup::HaikuApiA),
        ("claude", _, Some(CLAUDE_ACCOUNT_KEY_API_B)) => Some(ProviderGroup::HaikuApiB),
        ("claude", _, None | Some(CLAUDE_ACCOUNT_KEY_PLAN_A)) => Some(ProviderGroup::ClaudePlanA),
        ("claude", _, Some(CLAUDE_ACCOUNT_KEY_PLAN_B)) => Some(ProviderGroup::ClaudePlanB),
        ("pi", MODEL_DEEPSEEK_V41_FLASH, _) => Some(ProviderGroup::DsfApi),
        ("pi", MODEL_DEEPSEEK_V41_FLASH_FIREWORKS, _) => Some(ProviderGroup::DsfFireworks),
        _ => None,
    }
}

/// Accounts that can run `model` for an explicit `account` on `spawn_peer`: each Claude plan
/// and API account, the Codex plan and OpenAI API accounts, and the one provider behind a Pi
/// model. Empty for a model the catalog does not offer.
pub fn explicit_accounts(model: &str) -> Vec<&'static str> {
    let Some(spec) = MODELS.iter().find(|spec| spec.id == model) else {
        return Vec::new();
    };
    match spec.agent {
        "claude" => vec![
            CLAUDE_ACCOUNT_KEY_PLAN_A,
            CLAUDE_ACCOUNT_KEY_PLAN_B,
            CLAUDE_ACCOUNT_KEY_API_A,
            CLAUDE_ACCOUNT_KEY_API_B,
        ],
        "codex" => vec![CODEX_ACCOUNT_KEY_PLAN, CODEX_ACCOUNT_KEY_API],
        "pi" if model == MODEL_DEEPSEEK_V41_FLASH => vec![AccountKind::DeepSeek.as_str()],
        "pi" => vec![AccountKind::Fireworks.as_str()],
        _ => Vec::new(),
    }
}

/// Why `account` cannot run `model`, naming the accounts that can, or `None` when it can.
/// `quoted` is the caller's value already cut and quoted for display (`shown` in the protocol
/// crate, which this crate cannot reach).
pub fn explicit_account_rejection(model: &str, account: &str, quoted: &str) -> Option<String> {
    let valid = explicit_accounts(model);
    (!valid.contains(&account)).then(|| {
        format!(
            "The account {} cannot run {model}. Accounts that can: {}. Name one of them, or omit account for normal routing.",
            quoted,
            valid.join(", ")
        )
    })
}

/// Model ID for DeepSeek V4.1 Flash 1214, used by Pi for explicit-model chats.
pub const MODEL_DEEPSEEK_V41_FLASH: &str = "deepseek-ai/DeepSeek-V4.1-Flash-1214";
/// Model ID for the same DeepSeek model on Fireworks, the backup provider for DeepInfra.
pub const MODEL_DEEPSEEK_V41_FLASH_FIREWORKS: &str =
    "accounts/fireworks/models/deepseek-v4p1-flash-1214";
/// Model ID for GPT-6.1 Sol, kept so chats that stored it stay usable.
pub const MODEL_GPT_6_1_SOL: &str = "gpt-6.1-sol";
/// Model ID for GPT-6.1 Terra.
pub const MODEL_GPT_6_1_TERRA: &str = "gpt-6.1-terra";
/// Model ID for GPT-6.2 Astra, parked.
pub const MODEL_GPT_6_2_ASTRA: &str = "gpt-6.2-astra";
/// Model ID for GPT-6.2 Sol, the Codex default and the implementer plan step's model.
pub const MODEL_GPT_6_2_SOL: &str = "gpt-6.2-sol";
/// Model ID for GPT-6.3 Astra, the planner Codex plan step's model.
pub const MODEL_GPT_6_3_ASTRA: &str = "gpt-6.3-astra";
/// Model ID for GPT-6 Luna, used by the reviewer API step.
pub const MODEL_GPT_6_LUNA: &str = "gpt-6-luna";
/// Claude Code alias for the current Claude Fable model (Fable 5.2).
pub const MODEL_FABLE: &str = "fable";
/// Newest Claude Haiku.
pub const MODEL_HAIKU: &str = "haiku";
/// Newest Claude Opus.
pub const MODEL_OPUS: &str = "opus";
/// Newest Claude Sonnet, used by the implementer Claude step.
pub const MODEL_SONNET: &str = "sonnet";
/// Every model the server offers, Claude's first. Models and efforts here are the only ones a
/// chat may be created with or switched to; checked against `codex app-server` `model/list`.
pub const MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: MODEL_OPUS,
        label: "opus",
        agent: "claude",
        efforts: CLAUDE_EFFORTS,
        speeds: &[],
    },
    ModelSpec {
        id: MODEL_FABLE,
        label: "fable",
        agent: "claude",
        efforts: CLAUDE_EFFORTS,
        speeds: &[],
    },
    ModelSpec {
        id: MODEL_SONNET,
        label: "sonnet",
        agent: "claude",
        efforts: CLAUDE_EFFORTS,
        speeds: &[],
    },
    ModelSpec {
        id: MODEL_HAIKU,
        label: "haiku",
        agent: "claude",
        efforts: CLAUDE_EFFORTS,
        speeds: &[],
    },
    ModelSpec {
        id: MODEL_GPT_6_2_SOL,
        label: "sol",
        agent: "codex",
        efforts: CODEX_EFFORTS,
        speeds: &["priority", "ultrafast"],
    },
    ModelSpec {
        id: MODEL_GPT_6_3_ASTRA,
        label: "astra",
        agent: "codex",
        efforts: CODEX_EFFORTS,
        speeds: &["priority"],
    },
    ModelSpec {
        id: MODEL_GPT_6_LUNA,
        label: "luna",
        agent: "codex",
        efforts: CODEX_EFFORTS,
        speeds: &["priority"],
    },
    ModelSpec {
        id: MODEL_DEEPSEEK_V41_FLASH,
        label: "dsf",
        agent: "pi",
        efforts: PI_EFFORTS,
        speeds: &[],
    },
    ModelSpec {
        id: MODEL_DEEPSEEK_V41_FLASH_FIREWORKS,
        label: "dsf-fw",
        agent: "pi",
        efforts: PI_EFFORTS,
        speeds: &[],
    },
];
/// One OpenAI-compatible provider that serves a Pi model. A Pi child gets every provider's key
/// that is available, and the chat's model decides which provider it talks to.
pub struct PiProvider {
    /// Pi provider name, as written in its model catalog and `--provider`.
    pub id: &'static str,
    /// The one model this provider serves.
    pub model: &'static str,
    /// Environment variable that carries the key into the Pi child; also the SOPS object key
    /// extracted from `PI_SOPS_FILE`.
    pub api_key_env: &'static str,
    pub base_url: &'static str,
    pub thinking_format: &'static str,
    /// USD per million tokens, used only for Pi's estimate.
    pub cost_input: f64,
    pub cost_cache_read: f64,
    pub cost_output: f64,
}

/// Pi providers, DeepInfra first. Fireworks is the backup for the same DeepSeek model.
pub const PI_PROVIDERS: &[PiProvider] = &[
    PiProvider {
        id: PI_DEEPINFRA_PROVIDER,
        model: MODEL_DEEPSEEK_V41_FLASH,
        api_key_env: PI_DEEPINFRA_API_KEY_ENV,
        base_url: PI_DEEPINFRA_BASE_URL,
        thinking_format: PI_DEEPINFRA_THINKING_FORMAT,
        cost_input: PI_DEEPINFRA_COST_INPUT,
        cost_cache_read: PI_DEEPINFRA_COST_CACHE_READ,
        cost_output: PI_DEEPINFRA_COST_OUTPUT,
    },
    PiProvider {
        id: PI_FIREWORKS_PROVIDER,
        model: MODEL_DEEPSEEK_V41_FLASH_FIREWORKS,
        api_key_env: PI_FIREWORKS_API_KEY_ENV,
        base_url: PI_FIREWORKS_BASE_URL,
        thinking_format: PI_FIREWORKS_THINKING_FORMAT,
        cost_input: PI_FIREWORKS_COST_INPUT,
        cost_cache_read: PI_FIREWORKS_COST_CACHE_READ,
        cost_output: PI_FIREWORKS_COST_OUTPUT,
    },
];

/// The Pi provider that serves a model, if any.
pub fn pi_provider(model: &str) -> Option<&'static PiProvider> {
    PI_PROVIDERS.iter().find(|provider| provider.model == model)
}

/// Codex models out of service. No chat may be created with or switched to them, and a role
/// step whose model is here is unavailable. Move an entry back into `MODELS` to offer it again.
pub const PARKED_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: MODEL_GPT_6_2_ASTRA,
        label: "astra-6.2",
        agent: "codex",
        efforts: CODEX_EFFORTS,
        speeds: &["priority"],
    },
    ModelSpec {
        id: MODEL_GPT_6_1_SOL,
        label: "sol-6.1",
        agent: "codex",
        efforts: CODEX_EFFORTS,
        speeds: &["priority"],
    },
    ModelSpec {
        id: MODEL_GPT_6_1_TERRA,
        label: "terra",
        agent: "codex",
        efforts: CODEX_EFFORTS,
        speeds: &["priority"],
    },
];
/// Most notifications drained in one scheduler tick.
pub const NOTIFICATION_BATCH_SIZE: i64 = 32;
/// How often the browser renews its visible-chat presence (milliseconds; contract).
pub const NOTIFICATION_HEARTBEAT_MS: u32 = 15_000;
/// How long a visible-chat presence suppresses a push without renewal.
pub const NOTIFICATION_PRESENCE_TTL: Duration = Duration::from_secs(45);
/// Time allowed for one push service request.
pub const NOTIFICATION_SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a push service may retain a notification for an offline device.
pub const NOTIFICATION_TTL: Duration = Duration::from_secs(3600);
/// Object-key path of the OpenAI organization Admin key in OPENAI_SOPS_FILE. It reads cost
/// reports only (ADR 0059); it cannot call models, which keep using OPENAI_SOPS_KEY.
pub const OPENAI_ADMIN_SOPS_KEY: &[&str] = &["OPENAI_ADMIN_KEY"];
/// Day of the month (UTC) the OpenAI API credit resets: the ChatGPT plan renewal date.
/// The routing step marked exhausted by a quota error stays skipped until then.
pub const OPENAI_API_CREDIT_RESET_DAY: u32 = 1;
/// Maximum unarchived API reviewers mid-turn or active in the last TPM window.
pub const OPENAI_API_MAX_ACTIVE_REVIEWERS: usize = 4;
/// How long a tokens-per-minute rejection keeps new reviewers off the API.
pub const OPENAI_API_RATE_LIMIT_COOLDOWN: Duration = Duration::from_secs(2 * 60);
/// Whether role routing may use Luna API credit; explicit API model choices still work.
pub const OPENAI_API_ROUTING_ENABLED: bool = true;
/// Fraction of the API TPM limit available to recent uncached use plus projected reviewer requests.
/// The rest lets already running reviews finish as their contexts grow.
pub const OPENAI_API_TPM_BUDGET: f64 = 0.5;
/// Assumed organization tokens-per-minute limit for the API reviewer model, compared against
/// uncached tokens only (input, cache writes and output). The owner's usage showed cached input
/// does not trigger rate limits. The owner will check 2,000,000 against the OpenAI platform limits page.
pub const OPENAI_API_TPM_LIMIT: u64 = 2_000_000;
/// Rolling window for API token accounting and recently active reviewer reservations.
pub const OPENAI_API_TPM_WINDOW: Duration = Duration::from_secs(60);
/// Base URL of the OpenAI API, for the organization costs and API key listings (ADR 0059).
pub const OPENAI_COSTS_BASE_URL: &str = "https://api.openai.com/v1";
/// Longest part of OpenAI's own error message kept in a stored or shown error.
pub const OPENAI_COSTS_ERROR_MAX_CHARS: usize = 200;
/// Fewest trailing characters a listed key's redacted value must show before it can match the
/// model key, which is how BobLM finds its own key. A key matches only when its redacted prefix
/// and tail both agree, and spend is scoped to it only when exactly one key matches.
pub const OPENAI_COSTS_KEY_TAIL_CHARS: usize = 4;
/// Most pages followed in one costs or key listing. A month has at most 31 daily buckets.
pub const OPENAI_COSTS_MAX_PAGES: usize = 10;
/// Largest costs or key listing reply read before the request is abandoned.
pub const OPENAI_COSTS_MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// How long the server waits before polling the OpenAI costs API again after a success.
/// Provider cost data lags real use by hours, so a faster poll shows nothing new.
pub const OPENAI_COSTS_POLL_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Longest OpenAI request ID (`x-request-id` header) kept in a stored or shown error.
pub const OPENAI_COSTS_REQUEST_ID_MAX_CHARS: usize = 64;
/// How long the server waits before trying the OpenAI costs API again after a failure.
pub const OPENAI_COSTS_RETRY_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// How often the spend poller checks whether a poll is due.
pub const OPENAI_COSTS_TICK: Duration = Duration::from_secs(60);
/// Longest one request to the OpenAI costs or key listing API may take.
pub const OPENAI_COSTS_TIMEOUT: Duration = Duration::from_secs(20);
/// Home-relative SOPS file holding the OpenAI API key used by the Codex API account.
pub const OPENAI_SOPS_FILE: &str = "~/.config/sops/user-secrets.yaml";
/// Object-key path extracted from OPENAI_SOPS_FILE, never the whole document.
pub const OPENAI_SOPS_KEY: &[&str] = &["OPENAI_API_KEY"];
/// How old an upload that was never sent must be before the startup sweep deletes it.
pub const ORPHAN_UPLOAD_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// Pi context percentage at or above which boblm sends `/compact` before the next queued turn.
pub const PI_AUTO_COMPACT_PERCENT: u32 = 98;
/// Pi executable the driver launches (looked up on PATH).
pub const PI_BINARY: &str = "pi";
/// Thinking level used when a Pi chat has no explicit effort.
pub const PI_DEFAULT_EFFORT: &str = "high";
/// Thinking levels offered for Pi models: only high. Every Pi chat reasons, and some
/// providers disable reasoning unless the request asks for it. Pi sends these models a
/// Thinking levels offered for Pi models. Every Pi chat reasons, and DeepInfra disables
/// reasoning unless the request asks for it. Pi sends each level as DeepSeek's own
/// `reasoning_effort` (see the providers' thinking-format settings).
pub const PI_EFFORTS: &[&str] = &["medium", "high"];
/// Maximum provider diagnostic characters retained in a Pi error sentence.
pub const PI_ERROR_MAX_CHARS: usize = 512;
/// Largest peer-tool HTTP response the Pi extension reads.
pub const PI_MCP_MAX_BYTES: usize = MAX_BODY_BYTES;
/// Time allowed for a Pi peer-tool HTTP request.
pub const PI_MCP_TIMEOUT: Duration = Duration::from_secs(30);
/// DeepInfra's API key variable, also the SOPS object key and the Pi child's environment name.
pub const PI_DEEPINFRA_API_KEY_ENV: &str = "DEEPINFRA_API_KEY";
/// DeepInfra OpenAI-compatible API base URL; Pi appends `/chat/completions`.
pub const PI_DEEPINFRA_BASE_URL: &str = "https://api.deepinfra.com/v1/openai";
/// DeepInfra list cached-input price in USD per million tokens, used only for Pi's estimate.
pub const PI_DEEPINFRA_COST_CACHE_READ: f64 = 0.006;
/// DeepInfra list uncached-input price in USD per million tokens, used only for Pi's estimate.
pub const PI_DEEPINFRA_COST_INPUT: f64 = 0.20;
/// DeepInfra list output price in USD per million tokens, used only for Pi's estimate.
pub const PI_DEEPINFRA_COST_OUTPUT: f64 = 0.60;
/// Pi provider name for DeepInfra.
pub const PI_DEEPINFRA_PROVIDER: &str = "deepinfra";
/// Pi compat setting that sends `thinking` plus DeepSeek's native `reasoning_effort`.
pub const PI_DEEPINFRA_THINKING_FORMAT: &str = "deepseek";
/// Fireworks' API key variable, also the SOPS object key and the Pi child's environment name.
pub const PI_FIREWORKS_API_KEY_ENV: &str = "FIREWORKS_API_KEY";
/// Fireworks OpenAI-compatible API base URL; Pi appends `/chat/completions`.
pub const PI_FIREWORKS_BASE_URL: &str = "https://api.fireworks.ai/inference/v1";
/// Fireworks list cached-input price in USD per million tokens, used only for Pi's estimate.
pub const PI_FIREWORKS_COST_CACHE_READ: f64 = 0.003;
/// Fireworks list uncached-input price in USD per million tokens, used only for Pi's estimate.
pub const PI_FIREWORKS_COST_INPUT: f64 = 0.15;
/// Fireworks list output price in USD per million tokens, used only for Pi's estimate.
pub const PI_FIREWORKS_COST_OUTPUT: f64 = 0.60;
/// Pi provider name for Fireworks.
pub const PI_FIREWORKS_PROVIDER: &str = "fireworks";
/// Pi compat setting for Fireworks' reasoning control (see ADR 0026).
pub const PI_FIREWORKS_THINKING_FORMAT: &str = "deepseek";
/// Context window for the offered DeepSeek models on both providers.
pub const PI_MODEL_CONTEXT_WINDOW: usize = 1_048_576;
/// Maximum output tokens advertised to Pi for the offered DeepSeek models.
pub const PI_MODEL_MAX_TOKENS: usize = 131_072;
/// Pi wire protocol for both providers. The OpenAI-compatible path lets Pi send DeepSeek's
/// native `reasoning_effort` instead of an Anthropic thinking budget the providers ignore.
pub const PI_PROVIDER_API: &str = "openai-completions";
/// Provider SDK retries inside one Pi request. They happen before `agent_end`, so they keep
/// turn boundaries reliable; Pi's own turn retry is disabled because it emits `agent_end` first.
pub const PI_PROVIDER_MAX_RETRIES: usize = 2;
/// Time allowed for a Pi control response.
pub const PI_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Home-relative SOPS file holding the Pi provider credential; resolve its symlink at spawn.
pub const PI_SOPS_FILE: &str = "~/.config/sops/user-secrets.yaml";
/// Time allowed for Pi startup, tool discovery and session validation.
pub const PI_STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Instructions appended to Pi's system prompt for unattended chats.
pub const PI_SYSTEM_PROMPT_APPEND: &str = agent_system_prompt!();
/// Oldest a queued, held or unconfirmed message may be before it expires unsent.
pub const QUEUED_MESSAGE_MAX_AGE: Duration = Duration::from_secs(6 * 60 * 60);
/// Longest a runner sleeps before it rechecks its queue for expired messages.
pub const QUEUED_MESSAGE_SWEEP_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// IANA time zone for usage report dates, weeks and daily allowance deltas.
pub const REPORT_TIME_ZONE: &str = "America/Toronto";

/// Longest a server waits to connect to a newly launched session runner.
pub const RUNNER_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Largest local runner request or reply, including JSON escaping of message text.
pub const RUNNER_FRAME_BYTES: usize = MAX_BODY_BYTES * 8;
/// How often the server refreshes a remote runner's published status.
pub const RUNNER_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Local runner interface version. Incompatible runners must drain before upgrade.
pub const RUNNER_PROTOCOL_VERSION: u32 = 1;
/// Conversation silence required after a turn result before a requested runner restart.
pub const RUNNER_QUIET_PERIOD: Duration = Duration::from_secs(20);
/// Shortest wait before the server restarts the same chat's missing runner again.
pub const RUNNER_RELAUNCH_INTERVAL: Duration = Duration::from_secs(30);
/// Longest a local runner request may wait before its result becomes uncertain.
pub const RUNNER_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Default maximum wait for one chat to become quiet before restarting its runner.
pub const RUNNER_RESTART_WAIT: Duration = Duration::from_secs(30 * 60);
/// How often the scheduler looks for prompts that are due.
pub const SCHEDULER_TICK: Duration = Duration::from_secs(2);
/// How late a one-shot schedule may fire after its time (after downtime or while archived).
pub const SCHEDULE_MISSED_GRACE: Duration = Duration::from_secs(60 * 60);
/// How late a repeating schedule may fire; later than this it skips to its next time.
pub const SCHEDULE_ON_TIME_SLACK: Duration = Duration::from_secs(30);
/// How long a credential request waits for the owner before it expires.
pub const SECRET_REQUEST_TTL: Duration = Duration::from_secs(10 * 60);
/// Minimum observed context percentage before an agent may request early compaction.
pub const SELF_COMPACT_MIN_PERCENT: u32 = 50;
/// How long the runner waits for Claude to take a written message.
pub const SEND_WRITE_TIMEOUT: Duration = Duration::from_secs(60);
/// Time integration tests allow a fresh server to apply durable migrations and announce its listener.
pub const SERVER_STARTUP_TEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Environment variable carrying the chat's BobLM session ID into every agent process and
/// the commands and MCP helpers it starts. Stable for the life of the chat.
pub const SESSION_ID_ENV: &str = "BOBLM_SESSION_ID";
/// The SOPS command that writes credentials into encrypted files.
pub const SOPS_BINARY: &str = "sops";
/// Longest one SOPS command may run before it is killed.
pub const SOPS_TIMEOUT: Duration = Duration::from_secs(10);
/// How long SQLite waits on a locked database before failing. Every chat's runner and
/// the web server hold their own connection, so a slow commit can stall the others for
/// seconds. Keep this below RUNNER_REQUEST_TIMEOUT, or a wait turns into an uncertain outcome.
pub const SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(20);
/// Interval between keep-alive comments on event streams.
pub const SSE_KEEP_ALIVE: Duration = Duration::from_secs(15);
/// How often an idle event stream looks for new events.
pub const SSE_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// How long the browser waits on an open event stream that delivers nothing, not even a
/// keep-alive, before it drops the connection and reopens it from its last event. A
/// half-open connection otherwise looks healthy forever while the page shows stale state.
/// Three keep-alive intervals, so one slow keep-alive never causes a reconnect.
pub const SSE_SILENCE_MS: u32 = 45_000;
const _: () = assert!(SSE_SILENCE_MS as u128 >= 2 * SSE_KEEP_ALIVE.as_millis());
/// How old a top-level chat must be, archived or idle, before the stale-chat check flags it
/// for the owner's review (ADR 0057). Nothing is deleted.
pub const STALE_CHAT_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// How long after one run of the stale-chat check the next one runs, measured from a durable
/// last-run time. A deploy or restart never resets it (ADR 0057).
pub const STALE_CHAT_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a subagent may sit archived or idle before the stale-chat check deletes it
/// (ADR 0057).
pub const STALE_SUBAGENT_AGE: Duration = Duration::from_secs(stale_subagent_hours!() * 60 * 60);
/// Longest the runner waits for a stopped turn to report its result.
pub const STOP_RESULT_DEADLINE: Duration = Duration::from_secs(30);
/// Maximum parent links checked when authorizing a nested Codex subagent transcript.
pub const SUBAGENT_ANCESTRY_LIMIT: usize = 16;
/// Whether parents may grade subagents with `grade_subagent` and reviewer reports carry the
/// grading hint (ADR 0048). Turn it off once enough grades exist; stored grades stay untouched.
pub const SUBAGENT_GRADING_ENABLED: bool = true;
/// How long a subagent may sit idle before boblm archives it as a safety net.
pub const SUBAGENT_IDLE_ARCHIVE_AGE: Duration = Duration::from_secs(8 * 60 * 60);
/// How often an open subagent conversation refreshes (contract).
pub const SUBAGENT_POLL_MS: u32 = 2000;
/// How long an archived subagent is kept before the prune deletes it.
pub const SUBAGENT_PRUNE_AGE: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// How often the prune looks for archived subagents old enough to delete.
pub const SUBAGENT_PRUNE_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// Runaway backstop: maximum model calls since a subagent's latest parent message.
pub const SUBAGENT_ROUND_MAX_CALLS: i64 = 3_000;
/// Runaway backstop: maximum input, cache read/write and output tokens in one round.
pub const SUBAGENT_ROUND_MAX_TOKENS: i64 = 400_000_000;
/// Maximum transcript paths retained in the provider file index.
pub const SUBAGENT_TRANSCRIPT_CACHE_LIMIT: usize = 2048;
/// Maximum bytes scanned from a transcript for one history request.
pub const SUBAGENT_TRANSCRIPT_READ_BYTES: usize = 4 * 1024 * 1024;
/// Longest `tailscale serve status` may take when `boblm init` looks for a URL.
pub const TAILSCALE_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(2);

/// Usage percentage at which context and weekly meter fills turn red.
pub const USAGE_HIGH_PERCENT: u32 = 90;
/// Minimum interval between subscription usage snapshots from an existing child.
pub const USAGE_POLL_INTERVAL: Duration = Duration::from_secs(60);
/// Short deadline for optional read-only telemetry controls; expiration never stops an agent.
pub const USAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
/// Largest page body web_fetch reads before it stops, in bytes.
pub const WEB_FETCH_MAX_BYTES: usize = 5 * 1024 * 1024;
/// Longest text web_fetch returns after converting a page, in characters.
pub const WEB_FETCH_MAX_CHARS: usize = 100_000;
/// Most redirects web_fetch follows before it refuses the chain.
pub const WEB_FETCH_MAX_REDIRECTS: usize = 5;
/// Longest URL web_fetch accepts, in characters.
pub const WEB_FETCH_MAX_URL_CHARS: usize = 4096;
/// Time allowed for one web_fetch request.
pub const WEB_FETCH_TIMEOUT: Duration = Duration::from_secs(20);
/// User-Agent web_fetch sends so servers can identify boblm.
pub const WEB_FETCH_USER_AGENT: &str = "boblm/0.1 (web_fetch)";
/// `anthropic-version` header web_search sends to the Claude Messages API.
pub const WEB_SEARCH_API_VERSION: &str = "2026-10-21";
/// Reasoning effort web_search asks Luna for, on the Codex plan and the OpenAI API alike.
pub const WEB_SEARCH_CODEX_EFFORT: &str = "low";
/// Reasoning effort web_search asks Haiku for on a Claude plan account.
pub const WEB_SEARCH_CLAUDE_PLAN_EFFORT: &str = "low";
/// Most turns one web_search `claude -p` run may take (each search is one turn).
pub const WEB_SEARCH_CLAUDE_PLAN_MAX_TURNS: u32 = 6;
/// Time allowed for one web_search run through `claude -p` on a Claude plan account.
pub const WEB_SEARCH_CLAUDE_PLAN_TIMEOUT: Duration = Duration::from_secs(90);
/// Time allowed for one web_search run through `codex exec`, on either Luna account.
pub const WEB_SEARCH_CODEX_TIMEOUT: Duration = Duration::from_secs(90);
/// Longest answer text web_search returns, in characters.
pub const WEB_SEARCH_MAX_ANSWER_CHARS: usize = 40_000;
/// Longest query web_search accepts, in characters.
pub const WEB_SEARCH_MAX_QUERY_CHARS: usize = 2_000;
/// Largest Claude reply web_search reads before it stops, in bytes.
pub const WEB_SEARCH_MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// Most cited sources web_search lists.
pub const WEB_SEARCH_MAX_SOURCES: usize = 50;
/// Output token cap for one web_search request; Haiku 5.5 thinking is on by default and
/// counts against it.
pub const WEB_SEARCH_MAX_TOKENS: u32 = 4096;
/// Most searches the server-side web search tool may run for one web_search request.
pub const WEB_SEARCH_MAX_USES: u32 = 3;
/// Cheapest Claude model that supports the server-side web search tool (Claude Haiku 5.5).
pub const WEB_SEARCH_MODEL: &str = "claude-haiku-5-5";
/// Time allowed for one web_search request.
pub const WEB_SEARCH_TIMEOUT: Duration = Duration::from_secs(60);
/// Server tool version web_search sends. Haiku 5.5 takes the basic variant; the
/// `web_search_20260209` dynamic-filtering variant needs Opus 4.6+, Sonnet 4.6+ or Fable/Mythos.
pub const WEB_SEARCH_TOOL_TYPE: &str = "web_search_20250305";
/// Claude Messages API endpoint the web_search tool posts to.
pub const WEB_SEARCH_URL: &str = "https://api.anthropic.com/v1/messages";
/// Minutes in the provider's weekly subscription window.
pub const WEEKLY_USAGE_WINDOW_MINUTES: u64 = 10_080;

#[cfg(test)]
mod compact_prompt_tests {
    #[test]
    fn self_compact_rules_only_reach_claude_and_codex() {
        for prompt in [
            super::CLAUDE_SYSTEM_PROMPT_APPEND,
            super::CODEX_DEVELOPER_INSTRUCTIONS,
        ] {
            assert!(prompt.contains("Call BobLM's compact tool and then end your turn"));
            assert!(prompt.contains("Never compact mid-task or when the work is nearly done"));
        }
        assert!(!super::PI_SYSTEM_PROMPT_APPEND.contains("compact tool"));
        assert!(super::CLAUDE_SYSTEM_PROMPT_APPEND.starts_with(super::PI_SYSTEM_PROMPT_APPEND));
    }
}

pub mod claude_accounts;

#[cfg(test)]
mod limit_prompt_tests {
    use super::*;

    #[test]
    fn the_system_prompt_quotes_the_archive_limit_and_the_subagent_age_it_enforces() {
        assert!(PI_SYSTEM_PROMPT_APPEND.contains(&format!(
            "at most {ARCHIVED_CHAT_LIMIT} chats can be archived"
        )),);
        assert!(PI_SYSTEM_PROMPT_APPEND.contains(&format!(
            "for {} hours",
            STALE_SUBAGENT_AGE.as_secs() / 3600
        )));
    }
}

#[cfg(test)]
mod explicit_account_tests {
    use super::*;

    #[test]
    fn every_catalog_model_has_an_account_and_a_mismatch_lists_the_valid_ones() {
        for spec in MODELS {
            let accounts = explicit_accounts(spec.id);
            assert!(!accounts.is_empty(), "{}", spec.id);
            for account in &accounts {
                assert_eq!(explicit_account_rejection(spec.id, account, account), None);
            }
        }
        assert_eq!(
            explicit_accounts(MODEL_GPT_6_LUNA),
            [CODEX_ACCOUNT_KEY_PLAN, CODEX_ACCOUNT_KEY_API]
        );
        let refusal = explicit_account_rejection(MODEL_SONNET, CODEX_ACCOUNT_KEY_API, "x").unwrap();
        assert!(refusal.contains(CLAUDE_ACCOUNT_KEY_PLAN_B), "{refusal}");
        assert!(explicit_accounts("not-a-model").is_empty());
    }

    #[test]
    fn api_prices_match_aliases_and_versioned_ids_only() {
        let price = |agent, model| api_price(agent, model).map(|price| price.input);
        assert_eq!(price("codex", MODEL_GPT_6_LUNA), Some(0.10));
        assert_eq!(price("claude", MODEL_SONNET), Some(2.0));
        assert_eq!(price("claude", "claude-sonnet-5-6"), Some(2.0));
        assert_eq!(price("claude", "claude-opus-5-5-20261201"), Some(4.0));
        assert_eq!(price("claude", "claude-fable-5-2"), Some(8.0));
        // An older version has a different price, so it gets no estimate rather than a wrong one.
        assert_eq!(price("claude", "claude-fable-5-1"), None);
        assert_eq!(price("claude", "claude-sonnet-4-6"), None);
        assert_eq!(price("codex", "claude-sonnet-5-6"), None);
        assert_eq!(price("pi", MODEL_DEEPSEEK_V41_FLASH), None);
        // Every catalog model that an API account can bill has a price, except the DeepSeek
        // models, which Pi prices itself.
        for spec in MODELS.iter().filter(|spec| spec.agent != "pi") {
            assert!(api_price(spec.agent, spec.id).is_some(), "{}", spec.id);
        }
    }
}
