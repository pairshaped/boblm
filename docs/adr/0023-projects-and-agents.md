# 0023: Projects and agents per chat

## Projects

A project is a base directory the owner adds once. The sidebar lists projects, and each
project lists its chats. A chat is always created inside a project and works in that
project's directory, so no screen ever asks for a folder when starting a chat.

`addProject` takes a client-generated project ID, an absolute path to a directory that exists
on this machine, and an optional name (default: the last part of the path). The path is resolved
(`.`, `..`, doubled and trailing slashes, symlinks) before it is stored, so two spellings of one
folder are one project, and it is unique; the same ID with the same path is the same project, and
an ID or path already used for something else fails with a message saying so. `removeProject`
succeeds only for a project with no active (unarchived) chats; otherwise it says how many keep
it and asks the owner to archive them first. Any archived chats go with the project: each is
deleted exactly as a single archived chat is (ADR 0030), and nothing is deleted unless every
chat is archived. The browser asks for confirmation first. A failure part way leaves the rest in
place for a retry. Removing a project that is already gone succeeds, so a retry after a lost reply is harmless. Another device sees a changed project when its chat
list next refreshes (on reload, or when its tab returns to the foreground), since projects are
not part of the durable list stream. The database refuses a chat without a project.

Agents get the same view: `list_projects`, and `spawn_peer` takes an optional `projectId`
(default: the caller's own project) in place of a working directory (ADR 0015).

## Agents and models

A chat runs on Claude Code, Codex or Pi. Its model decides which: the catalog (the `MODELS` list in
the tuning crate, ADR 0018) names every model the server offers, the agent that runs it and the
reasoning efforts and optional speed tiers it accepts. Creating a chat picks a model and optionally an effort; the server
checks both against the catalog and records the agent. The agent never changes for the life of a
chat, so switching model inside a chat is limited to models of the same agent, and the message
says to start a new chat to use the other agent. The catalog's Codex entries match what
`codex app-server` reports through `model/list`, and a live check compares them.

The New chat dialog, opened from a project, asks for the model (one list, grouped by agent) and
the reasoning effort that model supports. The dialog opens on the server's suggested model
(see "New chat default") at `DEFAULT_EFFORT` (medium) when that model accepts it, including
browsers with an earlier remembered choice. Chats created in the dialog start at Normal speed.
Existing chats keep their stored model, effort and speed. Changing the model
in the footer preserves the speed if the new model supports it and otherwise
selects Normal.

## New chat default

A new owner chat starts on the model a planner spawn would get right now (ADR 0043): Opus on
the Claude plan or GPT-6.3 Astra on the Codex plan, whichever plan's weekly allowance resets
first, with the same cutoffs. The owner can still pick any model in the dialog, and running
chats never change.

The suggestion travels in the chat list. `listSessions` carries an optional `suggestedModel`
beside the model catalog, so no endpoint, stream event or poll is added. The browser already
refetches the list on connect, when a tab returns to the foreground, after a reconnect and when a subagent
changes (ADR 0036), and each reply replaces the previous suggestion; a reply without one clears it.
A suggestion is therefore as fresh as the last list the tab fetched, and the browser does not
remember it across a reload. The dialog uses it only when the catalog offers that model. When no
suggestion has arrived, is absent or is not offered, the browser uses `DEFAULT_MODEL` from
tuning (contract).

The server computes the suggestion with the planner resolver but reads allowance readings and
quota marks only. The open-chat provider caps limit what agents may spawn and never an owner
chat, so a full Codex or Claude group does not move the suggestion. When neither plan has
allowance there is no suggestion, because an owner chat is still allowed on an exhausted plan
and the compiled default stands.

## Claude accounts

Every new Claude chat stores its selected plan account key. A legacy null key
means `claude-plan-a`, the existing login. `claude-plan-b` and both API accounts
have isolated homes from `CLAUDE_ACCOUNT_HOMES`. New chats and subagents choose
their own enabled account using that account's usage; they never inherit the
parent's account. The runner sets the selected config home, preserves
`BOBLM_SESSION_ID`, and strips inherited API authentication from plan children.
API children receive only their own SOPS key. Account choice and idle transcript
handoff are specified in ADR 0047.

## Codex

Each Codex chat runs its own `codex app-server` process group and speaks JSON-RPC over stdio
(docs/live-codex-protocol.md). The driver turns Codex's notifications into the Claude-shaped
events the runner already consumes, which is why storage, the delivery state machine and the chat
are shared. Events keep the stored kind `agent_event`; their payloads have Claude's shape for every
agent.

Delivery follows ADR 0004. A message is consumed when Codex announces it as a user message item
carrying the ID BobLM gave it; an accepted request alone proves nothing. A steer goes to the running
turn. After an explicit stale-turn refusal, the driver reads the latest turn with
`thread/turns/list` and retries once with the same message UUID. If that turn has
ended, it starts a new one. Failed or malformed lookups and further refusals return
the message to the runner's rejection handling. A timeout on a message request
remains uncertain and is never replayed automatically. Child-thread notifications
cannot change the parent chat's turn or delivery state.

A final refusal is shown in the chat with its reason. Interrupt ends the turn with
its own result. Codex's steer does not cut a running tool, unlike Claude's.

Slash commands: `/compact` runs Codex compaction and shows the same marker; `/clear` starts a new
Codex thread, which reports a new conversation ID and shows the same marker (ADR 0019). Resume
continues the stored thread, and a failed resume is an error that says no new conversation was
started in its place.

Codex runs unattended, as Claude does (ADR 0010): approvals never, the sandbox off, the same
instruction to say what it needs in plain text, and any request that would wait for the owner is
declined. A chat with no Codex account key uses the owner's normal Codex home and configuration,
with only those settings overridden. The peer tools are given to it as an HTTP MCP server whose
capability travels in an environment variable, never an argument (ADR 0015).

Codex chats may select a `codex-plan` or `codex-api` account key. `CODEX_ACCOUNT_HOMES` maps
each key to a CODEX_HOME; the AgentFactory sets that home on the child. BobLM creates the API
home as a private directory, but its `config.toml` belongs to the owner, like
`~/.codex/config.toml`, so MCP servers and project trust added there persist. BobLM never writes
it. The factory selects the API provider with `-c` overrides that set only `model_provider` and
`model_providers.boblm-openai-api`: `env_key = "OPENAI_API_KEY"` and the Responses wire API. The
key is extracted from SOPS for each spawn and placed only in the child's environment. It is
never written to auth.json, a file, or an argument. The API account uses the stable
BobLM-assigned identity `openai-api`, and missing rate-limit or credit data is tolerated. A
missing key refuses that spawn with a plain sentence naming the SOPS path and the next step.

Codex startup on the API home holds an exclusive file lock through the initialize handshake. The
first Luna and Sol children therefore serialize their one-time state initialization instead of
racing on a brand-new home. The lock is advisory and local to the API home; the owner's normal
Codex home is not locked.

## Storage

Sessions persist `project_id`, `agent` and the provider-neutral `agent_session_id`.
The resume ID belongs to the chat's provider. Provider events use `agent_event`,
and conversation changes use `agent_session_changed`.

## Model catalog and labels

`MODELS` in `crates/tuning/src/lib.rs` offers exactly nine models: opus, fable (Claude Fable, currently 5.2), sonnet, haiku,
sol (`gpt-6.2-sol`, also `CODEX_DEFAULT_MODEL`), astra (`gpt-6.3-astra`), luna (`gpt-6-luna`) and the
Pi-backed dsf (`deepseek-ai/DeepSeek-V4.1-Flash-1214`) and dsf-fw (the same model on Fireworks). Each entry has a short `label` for tight places:
the model selectors, the drawer header and tool text. Tool text shows `label (id)` where there
is room. Labels are unique across `MODELS` and `PARKED_MODELS`, because `spawn_peer` resolves a catalog label to its model ID.
`PARKED_MODELS` holds out-of-service models: astra-6.2 (`gpt-6.2-astra`), sol-6.1 (`gpt-6.1-sol`) and
terra (`gpt-6.1-terra`). They keep their labels on stored chats, but no chat can be created with or
switched to them. Stored settings, routing state, Pi's models.json and every `model` argument keep
the full ID.

A newer version replaces the ID in tuning and nothing else; the role table points at the same
named constants. A chat whose stored model is no longer offered keeps launching, resuming and
archiving, because only `check_choice` (create, switch and spawn) reads the catalog. Switching
to a model outside the catalog is refused.

`bin/check-codex-models` asks the real `codex app-server` for `model/list` and reports any catalog Codex
model the server dropped, any new visible non-5.x server model the catalog lacks, and the server default
versus `CODEX_DEFAULT_MODEL`; it exits 1 when a catalog model is missing and is not part of `bin/check`.
