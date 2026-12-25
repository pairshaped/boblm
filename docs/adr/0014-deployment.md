# 0014: Local deployment and configuration

`boblm serve` listens on 127.0.0.1 over plain HTTP. TLS and HTTP/2 come from
a reverse proxy (Caddy) bound to the WireGuard interface in front of it, with a
real certificate and response buffering off (`flush_interval -1`) so SSE streams
flow. The server holds no TLS code and never listens on a non-loopback address. HTTP/2 matters because every open session
holds an event stream; over plain localhost HTTP/1.1 a browser allows about six
connections per host, so normal use goes through the proxy's WireGuard address.

The browser app is installed as a Dock app on the Mac (Safari's Add to Dock
works for any site) and added to the home screen on the phone.

Instance configuration is one JSON file holding the bearer token, database path, port and
web asset location. `boblm init` creates it: a token of at least 32 bytes from
the operating system's random source, file mode 0600, no overwrite of an existing
file, a database path in the user's data directory, and a printed URL. `boblm
serve` refuses or warns when the file is readable by group or others. The token
is entered once per browser and kept in local storage; a Lock action clears it
and disconnects that browser's streams without stopping agents.

The built web assets are embedded in the binary so a single file runs the app,
and database migrations are embedded likewise. Releases build with a thin-LTO,
stripped profile and keep unwinding enabled so a panic in one session task does
not end the process.

Tunable behavior (timeouts, limits, Claude launch options) is not in that file;
it lives in the tuning crate and changes with a rebuild (ADR 0018).

A systemd unit runs `boblm serve` and the reverse proxy runs in
front of it as its own service. Session runners live in separate user systemd units (ADR 0040).
Restarting the web server detaches its clients and leaves provider processes,
subagents and background jobs running. Each unit keeps `KillMode=control-group`:
stopping a runner or losing its process clears that runner's descendants.

`bin/restart` checks the authenticated runtime-capability reply against the web
unit's actual MainPID. A matching persistent-runner server can restart while
agents are working. Missing capabilities, a mismatched PID or a legacy server
fall back to the idle guard, which checks twice before restart. `--wait SECONDS`
waits for legacy chats to become idle; `--force` explicitly interrupts a legacy
server's work; `--detach SECONDS` schedules the same command separately. The
first rollout from a legacy release still stops the agents it owns.

The service runs the installed binary named by the unit's `ExecStart`, normally
`~/.local/bin/boblm`. Install a release by building the web assets it embeds, then the
binary, and replacing the file atomically:

    (cd web && npm run build)
    cargo build -j4 --release --workspace
    install -m 755 target/release/boblm ~/.local/bin/boblm.new
    mv ~/.local/bin/boblm.new ~/.local/bin/boblm

The binary records the git commit it was built from, and whether its build inputs (`crates`,
`web`, `Cargo.toml`, `Cargo.lock`) had uncommitted changes, in `crates/server/build.rs`; `boblm version` (or `--version`) prints `boblm COMMIT`,
with ` (dirty)` appended for a modified tree, or `boblm unknown` when built outside a git
checkout. Cargo reruns the build script when HEAD, its branch ref, the index or the source
trees change. Before restarting, `bin/restart` runs the unit's binary with `version` and
refuses, with a plain-English message and the install commands, when the build inputs at its
commit differ from the checkout's HEAD, the build was dirty, or the binary cannot report a
commit. A later commit that touches only docs or Beans leaves the binary current. `--allow-stale`
skips this check to restart an older build on purpose. `--force` only concerns busy chats and
never skips it. `--detach` checks up front and again when the delayed restart fires.

Work on BobLM itself runs against a separate dev instance, not the real server, so testing never targets real chats. `bin/dev-instance start|restart|stop|status|token` builds
the web assets and the server, then runs `boblm serve` with its own config: its own port
(3017 by default), token and database under `$HOME/.local/share/boblm-dev/NAME`, never the live
database. `--copy-db` seeds it once from a read-only backup of the live chats; a chat resumed
in both places would drive one agent session twice, so use it sparingly. The config sets
`webRoot` to `web/dist`, so a web-only change needs `npm run build` and no restart. `restart`
builds before replacing the web process and keeps its session runners alive.
`stop` also stops that dev database's runner units, so explicit cleanup leaves no
agent descendants. Other instances have different unit prefixes. It listens on
127.0.0.1 only; the script prints a hint to reach it from another
device (an HTTPS reverse proxy on the WireGuard address, or an SSH tunnel) and
configures nothing. `bin/test-dev-instance` covers the script with a fake server.

The server shrinks what it sends. The embedded browser files carry a content hash and a
gzip copy, so a reload costs a `304 Not Modified` instead of the whole script. JSON replies
to commands, such as the chat list and chat history, are gzipped when the browser accepts it
and the reply is over 1 KB. Event streams and uploaded files are never compressed: a stream
must reach the browser as it is produced. This matters because the owner's devices reach the
server over a tailnet, about 100 ms away, where bytes and round trips are what a reload feels.
The browser also remembers the last chat list and last open chat in local storage and shows
them at once while the fresh list loads.
