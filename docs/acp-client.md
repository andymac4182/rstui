# ACP client

`rstui-acp-client` is a full-screen [Agent Client Protocol][acp] chat client
built **entirely on the rstui framework**. It is the proof that the framework
scales to a real, streaming, plugin-extensible application — and a worked
example of every doc on this site.

[acp]: https://agentclientprotocol.com

## Why it exists

It demonstrates, in one binary, the things the rest of the docs describe in
isolation:

- the [pure-projection model](architecture.md) at application scale;
- the [async event loop](adr/0011-async-event-loop.md) (`run_async`) driving a
  streaming JSON-RPC agent without making the reducer async;
- a [deny-by-default plugin layer](plugins.md) reusing ADR 0007's posture;
- the [`Harness`](testing.md) deterministically testing every screen with no
  terminal, no tokio, no agent process.

## Architecture: the determinism split

The crate is split so **all UI logic is headlessly testable** while the binary
owns only the terminal + async plumbing:

| Module | Role | Async? |
|--------|------|--------|
| `app` | The rstui `App`: chat model, `update` reducer, pure `view`. Every screen reachable from a `Harness` test. | no |
| `acp` | The ACP transport: a tokio task owning the agent child process, speaking ACP v1 or the opt-in v2 preview over stdio via `agent-client-protocol`, bridged to the reducer over channels. | yes |
| `registry` | The ACP registry loader + the agent-picker model. | no |
| `plugin` | The deny-by-default plugin extension layer (powerline footer, slash commands, ask-user overlay). | task |
| `input` | The async terminal `AsyncEventSource`. | yes |
| `ui` | The pure view: screen layout + widget composition. | no |

```
 terminal ──input(AsyncEventSource)──┐
                                     ▼
 agent child ◀─acp (tokio task)─▶ channels ─▶ app::update (sync reducer) ─▶ app::view ─▶ rstui frame
 plugin procs ◀─plugin layer───────┘                ▲
                                                    └ run_async (ADR 0011) multiplexes
                                                      input · agent events · plugin events · ticks
```

The reducer is synchronous and determinism-first. Async ACP streaming and
plugin processes run in separate tokio tasks and reach the reducer **only as
messages over channels** — exactly the [ADR 0011](adr/0011-async-event-loop.md)
"only IO multiplexing is async, the reducer is unchanged" rule. That is why
`app` is fully `Harness`-testable.

## Running it

```sh
cargo run -p rstui-acp-client                 # picks an agent from the registry
cargo run -p rstui-acp-client -- --cmd "python my_acp.py"   # custom local-stdio ACP command
cargo run -p rstui-acp-client -- --profile mydev            # a named recipe (command + plugins)
RSTUI_ACP_AGENT="./my-acp" cargo run -p rstui-acp-client     # …or via the env var
cargo run -p rstui-acp-client -- --help       # CLI options
cargo test -p rstui-acp-client                # the reducer + screens, headless
```

**Custom ACP command.** `--cmd <cmd>` (synonyms: `--agent`, `--command`) or
the `RSTUI_ACP_AGENT` env var name an arbitrary executable to launch and
speak ACP to over its stdio — a local dev build, `python my_acp.py`, any
ACP server — bypassing the registry. The crate sets `default-run`, so
`cargo run -p rstui-acp-client -- …` is unambiguous even though it ships
nine binaries; the `--` before the switch is required (it separates Cargo's
args from the program's). Both `--cmd value` and `--cmd=value` work (same
for `--agent`/`--command`/`--profile`/`--plugin`). The command is
**shell-split** (single/double quotes and `\` escapes honored), so spaced
paths and quoted args survive:
`--cmd 'python "/p with space/s.py" --flag'`.

The target **must speak ACP** (JSON-RPC 2.0) over stdio and write *nothing
else* to stdout — logs, banners, or `npx`/`npm` progress on stdout will
stall the JSON-RPC handshake. Rather than freezing on "spawning…", the
handshake is bounded (`RSTUI_ACP_CONNECT_TIMEOUT`, default 30 s): on
timeout you get an actionable error and return to the picker; the agent's
**stderr** is in the `/log` overlay.

**Agent profiles.** For a repeatable setup, put named recipes in
`~/.config/rstui/acp-client.agents` (`RSTUI_ACP_AGENTS_FILE` overrides) — a
minimal, dependency-free INI:

```ini
[mydev]
command = ./target/debug/my-acp --stdio
plugin  = rstui-acp-plugin-git
plugin  = ./plugins/notes
```

`--profile mydev` then launches that command with those plugins. A
profile's `command` only fills in when no explicit `--cmd` was given, and
its `plugin =` lines merge with any `--plugin`. Full precedence:
**`--cmd` › `--profile` › `RSTUI_ACP_AGENT` › the picker** (which also
offers a **"Custom command…"** entry).

`Config` is resolved from CLI/env *before* the terminal is taken over; `run`
then composes `TerminalGuard` + `CrosstermBackend` + the async terminal events
+ `run_async` into the live client.

## Restore an ACP session

The default client negotiates [ACP v1](https://agentclientprotocol.com/protocol/v1/initialization).
It keeps the session, active turn and approval queue on one connection.
Opening a different agent invalidates replies from the old connection.

* **Continue a conversation** with `/resume`. The local picker selects the
  current command and working directory. When the agent advertises
  [session loading](https://agentclientprotocol.com/protocol/v1/session-setup),
  the client stages its replay, including user messages, before replacing
  the transcript and switching subsequent prompts and settings to that ID.
  A rejection, timeout or oversized replay leaves the current session in
  place. A replay can contain up to 16,384 events after merging text chunks
  and 32 MiB of serialized updates.
* **Change the mode or model** with `/mode` or `/model`. Each picker uses the
  agent's [session config option](https://agentclientprotocol.com/protocol/v1/session-config-options)
  ID, follows changes to the available choices and falls back to the legacy
  method for that category when needed.
* **Review a tool request** with the arrow keys and Enter. Esc cancels the
  current request. Up to 128 requests can wait in order while updates keep
  arriving. Cancelling a turn withdraws unanswered requests. Wait until the
  turn finishes to submit a new prompt or load another session. Pressing
  Enter on a text draft during a turn keeps it in the composer.

Run `cargo test -p rstui-acp-client --lib acp::driver::session_test` to
exercise both ends of a JSON-RPC connection over in-memory byte streams.
These tests run without an external agent or a sign-in.

## Connect a TanStack agent

The [TanStack AI adapter](https://github.com/TanStack/ai/blob/main/docs/harness/acp.md)
uses the [ACP v2 preview](https://agentclientprotocol.com/protocol/v2/initialization).
Run the command below with your local stdio adapter. A lower negotiated
version stops the handshake and prompts you to reconnect in default v1 mode.

```sh
cargo run --release -p rstui-acp-client -- --acp-v2 --cmd "node agent.mjs"
```

* **Restore a thread** with `/resume`. The client merges the local index
  with up to 100 distinct sessions from the same working directory across
  16 pages. It keeps your selection during a refresh. Successful
  `session/resume` switches the active ID, clears the prior transcript and
  closes the previous session. The agent retains the conversation context.
  This preview displays new messages from that point. A failed resume
  leaves the current session active.
* **Follow a turn** as replies, thoughts, plan updates and tool results
  arrive. The client associates chunks and final snapshots by message ID.
  A prompt acknowledgement leaves the turn open until an idle update.
  `/model` and `/mode` reflect the agent's select options.
* **Review a question** in the
  [elicitation](https://agentclientprotocol.com/protocol/v2/elicitation)
  dialog. Tab moves between fields, the arrow keys change choices and
  Space toggles a box. Enter validates the answers. Review them with Tab,
  then use N to edit or Y to send. ACP v2 allows flat fields with scalar
  values and string lists. The client rejects nested objects and other
  unsupported forms with an invalid-parameters error. The standalone
  [questionnaire](building-apps.md#build-a-form-from-json-schema) can use nested
  objects outside ACP.
  Keep credentials and payment details out of forms.
* **Review an external link** by checking the requesting agent and
  canonical HTTPS origin first. Y reveals the link for you to open
  manually. Enter acknowledges consent. This never launches a browser
  or reports a successful login. Ctrl+D declines and Esc cancels either
  type of request. The client accepts session-scoped questions during
  active turns. Request-scoped and background questions are cancelled.

The preview omits the raw protocol stream from the wire console. The
composer, input history and plugins do not receive form edits. The agent
can still log or echo what you send. Only run trusted commands. The
preview covers text sessions with interactive requests. Agent authentication,
provider management, remote file access and terminal execution are outside
this client adapter.

### Check interoperability locally

Run the optional Node test to exercise the real agent transport with an
in-memory host. It needs no model, accounts or API calls. Installation
uses the npm registry. The test opens a session, restores an earlier
thread, rejects a tool, answers a form, declines a sign-in link and checks
the values that reach the resumed thread.

```sh
fixture="$(mktemp -d)"
cp crates/rstui-acp-client/tests/fixtures/tanstack.mjs "$fixture/"
npm install --prefix "$fixture" --no-audit --no-fund --ignore-scripts --save-exact \
  @tanstack/ai-acp@1.2.2 @tanstack/ai@1.15.0 \
  @tanstack/ai-harness@0.9.0 @tanstack/ai-sandbox@1.7.3
RSTUI_TANSTACK_AGENT="$fixture/tanstack.mjs" \
  cargo test -p rstui-acp-client --test preview -- --ignored
```

The regular Rust tests exercise both sides of a local byte stream,
including request withdrawal, late updates, explicit null values,
invalid links, failed session switches and protocol negotiation.

## Feature timeline

The client was built in iterations, each a merged slice on `main`:

| Iter | Feature |
|------|---------|
| 1 | Slash commands + autocomplete (`/help`, `/agents`, `/clear`, `/new`, `/quit`, `/todos`, `/details`, `/log`, `/cancel`); a popup merging built-in, agent-advertised and plugin-contributed commands |
| 2 | Todos panel — a sidebar driven by ACP `session/plan_update`, auto show/hide, `/todos` toggle |
| 3 | Rich, customizable tool calls — tool-call blocks with formatted output, status badges, expandable details |
| 4 | Plugins in the TUI — the reference plugins, the plugin SDK, the in-client plugin host, the permission UX |
| 5 | Agent-driven UI — the `initialize` `_meta` advertises the renderable catalog (A2UI inline catalog + json-render catalog/prompt); an agent-sent A2UI / json-render document is detected and rendered in the transcript via `rstui-jsonui`, and is **interactive** — it opens in a **live pane on the right** of the chat with keyboard focus (`Tab` in/out, focus-ring nav, type into bound fields, `Enter` submit) and mouse; a click/submit round-trips the **exact spec envelope** (A2UI `{action:{…,context}}` / json-render `{action,params}`) with typed values resolved from the now-updated model, a two-way control (checkbox/tab/`setState`) mutates a caller-owned stateful `RichDoc` that **persists**, and an agent follow-up for the same surface folds back into the open pane (loop closed); **charts** (Bar/Line/Pie/Sparkline/Scatter/Histogram/StackedBar/Heatmap) and **theme-token colours** work in both formats; **`/render [request]`** primes *any* agent with the json-render format + catalog as a prompt (works without `_meta` support) ([ADR 0017](adr/0017-ai-app-widgets-and-declarative-agent-ui.md), [Agent UI](agent-ui.md)) |
| 6 | [Codex-CLI parity](acp-client-codex-parity.md) — **W1-1** composer **input history** (↑/↓ recall, readline rule, draft restored, deduped, persisted to `~/.config/rstui/acp-client.history`, `RSTUI_ACP_HISTORY` overrides); **W1-2** `/copy` the last agent answer to the system clipboard via OSC 52 (dependency-free, terminal-gated); **W1-3** **terminal title** via OSC 2 reflecting agent + state (a `● … approval needed` tab is visible while backgrounded); **W1-4** turn-completion **bell** (`/bell` toggle, `RSTUI_ACP_BELL` default); **W1-5** `/init` & `/review` canned, agent-agnostic prompts (AGENTS.md / review-my-changes); **W1-6** `/transcript` full-screen pager — scroll (`jk`/arrows/PgUp-Dn/`g`/`G`) + incremental `/` substring filter, a pure projection reusing the exact rendered transcript |
| 7 | [Codex-CLI parity](acp-client-codex-parity.md) Wave 2 (ACP-wired) — **W2-1** `/status` overlay: session config (agent, cwd, connection, model, theme, keymap, history, bell) + **token usage** folded from the ACP `usage_update` notification (tokens in context + % of the window); **W2-2** `/model` picker — the agent's `NewSessionResponse.models` catalogue, Enter issues `session/set_model`, the `ModelSelected` ack updates the active model; **W2-3** `/mode` picker — the agent's `NewSessionResponse.modes` (how Codex's plan/approval modes reach a generic client); Enter issues typed `session/set_mode`, and an agent-initiated `current_mode_update` is reflected too; **W2-4** `/resume` — every started session is persisted to `~/.config/rstui/acp-client.sessions`; the picker lists them newest-first and Enter issues typed `session/load` (the agent replays its history through the normal notification path); **W2-5** `@`-mention **fuzzy file completion** — typing `@token` opens a bounded-cwd-scan popup (basename-prefix > substring > path), Tab/Enter inserts the path; mutually exclusive with the slash popup; `user@host` is not a mention; **W2-6** **sign-in** — when the agent rejects `session/new` and advertises auth methods the driver runs the ACP `authenticate` handshake (retrying `session/new` after); a sign-in picker auto-opens, `/login` reopens it |
| 8 | [Codex-CLI parity](acp-client-codex-parity.md) Wave 3 — **W3-2** `/diff`: a captured `git diff HEAD` (+ untracked) in a scrollable, unified-coloured overlay (shelled out via `Cmd::perform`, the registry pattern). W3-1 (external `$EDITOR`) and W3-3 (image paste) are deliberately scoped out — see the parity doc for the rationale |
| 9 | Custom ACP commands — **CC-1** first-class custom-command switch (`--cmd`/`--command` synonyms for `--agent`, `RSTUI_ACP_AGENT` env, `default-run` so `cargo run -p rstui-acp-client -- …` is unambiguous); **CC-3** named **agent profiles** (`--profile <name>` → a `command`+`plugin` recipe from `~/.config/rstui/acp-client.agents`, a dependency-free INI); **CC-2** an in-app **"Custom command…"** picker entry (`c` opens an inline input — launch any local-stdio ACP server with no flag/restart, even while the registry is still loading). Precedence: `--cmd` › `--profile` › `RSTUI_ACP_AGENT` › the picker. Persistence is the user-owned profiles file (no extra ad-hoc store). **CC-4** robust launch: the command is shell-split (quotes/escapes) and the ACP handshake is bounded by `RSTUI_ACP_CONNECT_TIMEOUT` (default 30 s) with an actionable error instead of an eternal "spawning…". **CC-5** a live **ACP wire console**: the raw client↔agent stdio (tee'd transparently), auto-shown while connecting and auto-closed once ready, pinnable any time with **F2** / `/wire` — the tool for debugging a custom server that won't connect |
| 10 | Composer **readline / emacs editing** — the message composer answers the full GNU-readline key vocabulary every shell user already has in their fingers. Caret motion: `Ctrl+A`/`Ctrl+E` line start/end, `Ctrl+B`/`Ctrl+F` by character, `Alt+B`/`Alt+F` (and `Ctrl`/`Alt`+`←`/`→`) by word, `Alt+<`/`Alt+>` to the composer ends. A **kill ring**: `Ctrl+W` (whitespace-word) / `Alt+⌫` (word) / `Ctrl+U` kill backward, `Ctrl+K` / `Alt+D` kill forward — consecutive kills coalesce, `Ctrl+Y` yanks, `Alt+Y` yank-pops through the ring. `Ctrl+T` / `Alt+T` transpose characters / words; `Alt+U`/`Alt+L`/`Alt+C` upper/lower/capitalize the word; `Alt+\` deletes surrounding whitespace. **Per-line undo** on `Ctrl+_` (a typing run is one step; the kill ring is global, undo is reset per recalled line) and `Alt+R` revert-line. Plus `Ctrl+P`/`Ctrl+N` history, `Ctrl+D`/`Ctrl+H` delete, `Alt+.` yank-last-arg, `Ctrl+L` redraw, `Ctrl+G` dismiss-popup, `Ctrl+J` accept-line. **Incremental history search** on `Ctrl+R` (reverse) / `Ctrl+S` (forward): the typed query substring-matches a past prompt shown live in the composer, `Ctrl+R`/`Ctrl+S` step through matches, the block title shows the `` (reverse-i-search)`query': `` prompt, `Ctrl+G` aborts (restoring the draft) and `Enter` accepts *and* submits. The editing logic lives in the unit-tested `readline` module ([`ReadlineState`] — kill ring + undo + last-command bookkeeping); the keys are wired raw in `chat_key` (ADR 0015). The keymap editor moved off `Ctrl+K` (which the composer now claims for `kill-line`) to **`Ctrl+X`** |
| 11 | **Auto-growing composer** — the message input box is no longer a fixed 5-row box. It grows a row at a time as the draft gains lines or a long line wraps, and shrinks back as text is removed, down to a one-row minimum; it is capped so the transcript always keeps room, and past the cap the composer scrolls to keep the caret visible. The sizing — [`composer_box_height`](../crates/rstui-acp-client/src/ui.rs) plus the caret/scroll measures — is a pure function of the draft, shared by the renderer and the click hit-test so the transcript/composer split can never desync (ADR 0012). |

[`ReadlineState`]: ../crates/rstui-acp-client/src/readline.rs

## The plugin layer

The ACP client's plugin layer **deliberately does not depend on
`rstui-plugin-host`**. The two solve different problems:

| | `rstui-plugin-host` | the ACP client's `plugin` layer |
|--|---------------------|----------------------------------|
| Hooks model | security capability mediation (`SessionStart`/`BeforeCapability`/`SessionEnd`) | **UI extension** (powerline footer, slash commands, ask-user overlay) |
| Wire | length-prefixed binary frames | JSON-RPC 2.0 (`rstui-acp-plugin-sdk`) |
| Shares | — | reuses ADR 0007's *posture*: separate process, deny-by-default |

The wire, transports and plugin-author API live in the sibling crate
**`rstui-acp-plugin-sdk`**, shared by the client (host side) and every
reference plugin.

A plugin can `RegisterKeybinding` a chord to one of its commands. Both the
registration side (the plugin-declared string) and the runtime side (the
pressed key) are canonicalised through the shared
[`rstui-keymap`](keymaps.md) `Chord` (ADR 0015), so a plugin's `"ctrl+g"`
and a pressed `Ctrl+G` meet in one vocabulary — the *same* engine the
kitchen sink uses for its shell bindings.

### Customisable keymap

The client's **global commands** — quit (`Ctrl+C`/`Ctrl+Q`/`F10`), the
help overlay (`F1`), and the keymap settings panel (`Ctrl+X`) — are
semantic `Action`s resolved through the shared
[`rstui-keymap`](keymaps.md) engine, *after* the plugin-chord layer (a
plugin binding still wins) and before the screen dispatch. So they are
remappable two ways: in-app — open help with `F1` and press **`k`** (the
universal gateway, the same two keystrokes in every rstui app), or the
`Ctrl+X` shortcut directly (surfaced in the footer and the help sheet) —
opening the shared
[`KeymapView`](widgets/overlays-and-control.md#keymapview) widget (the
exact one the kitchen sink and git-review use): select a row, `r`/`Enter`
to capture a new key, `x` to disable; or a `RSTUI_KEYMAP=/path/to/keymap`
config file (mirrors `RSTUI_THEME`, applied in `run()` — see
[keymaps.md](keymaps.md)).

The deeply contextual keys — the composer's text entry (a full
**readline / emacs** editing surface, see iteration 10 above), the
modal/permission/ask dialogs, the slash-completion popup — stay raw *by
design*: ADR 0015 keeps the keymap shell-level, the same boundary the
kitchen sink and git-review draw for text/motion keys. That is also why
the keymap editor sits on `Ctrl+X`, never `Ctrl+K`: a global binding must
not shadow a composer readline key.

### Reference plugins

Self-contained binaries under `crates/rstui-acp-client/src/bin/`, each a
worked example of the SDK:

| Plugin | Contributes |
|--------|-------------|
| `rstui-acp-plugin-powerline` | a right-aligned powerline status footer |
| `rstui-acp-plugin-git` | git branch/status footer segments |
| `rstui-acp-plugin-btw` | a `/btw` slash command |
| `rstui-acp-plugin-ask-user` | an ask-user modal overlay during a turn |
| `rstui-acp-plugin-fortune` | a `/fortune` command |
| `rstui-acp-plugin-history` | session history |
| `rstui-acp-plugin-pomodoro` | a pomodoro timer footer |
| `rstui-acp-plugin-session` | session controls |

```sh
# the client auto-discovers reference plugins; or pass them explicitly via Config
cargo run -p rstui-acp-client
```

## Where to read more

- Rendering an agent's A2UI / json-render UI + the catalog handshake: [Agent UI](agent-ui.md) (ADR 0017).
- The general plugin security model: [Plugin system](plugins.md) (ADR 0007).
- The async loop it rides on: [ADR 0011](adr/0011-async-event-loop.md).
- The model it follows: [Architecture](architecture.md).
- How to test an app like this without a terminal: [Testing](testing.md).
