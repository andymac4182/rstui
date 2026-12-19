# ADR 0027 · Application services and persistence

- **Status** Implemented on the performance branch, pending maintainer review
- **Date** 2026-12-19
- **Related** [Widget boundaries](0002-widget-crate-boundary.md) and
  [composition](0012-widget-composition-and-layout-model.md)

## Context

A full-screen application needs to load data, retain it while a request runs,
store preferences and handle late responses. The view can redraw thousands of
times while a single request is pending. Network access or parsing inside a
widget would tie those costs to the redraw rate.

## Decision

Provide a single [`rstui` entry point](../../crates/rstui/src/lib.rs).
It re-exports the smaller crates, installs a per-run render cache, and runs
the pooled terminal shell. Applications may still depend on individual
crates. The default features include keymaps, themes and local data. HTTP,
SQLite, code editing and the async shell are opt-in.

[`rstui-data`](../../crates/rstui-data/src/lib.rs) depends on the runtime.
Its request tickets move through `Cmd` and return as app messages. Reducers
accept the current reply, invalidate derived values and decide whether to
navigate or retry. Mutable app state stays with the reducer. Synchronous
I/O belongs on workers. The in-memory harness settles commands inline.

| Concern | Boundary |
|---|---|
| Server state | Bound the working set. Deduplicate requests, discard obsolete replies and retain committed values for rollback. [Observers](../building-apps.md#follow-a-resource-while-its-screen-is-active) defer work while hidden, offline or waiting on a parent. |
| Live changes | Bounded channels apply ordered batches with explicit producer backpressure. The consumer caps work per tick. |
| Persistence | Versioned JSON for single-writer documents. SQLite transactions and conditional revisions for competing writers. |
| Offline edits | The [durable outbox](../building-apps.md#save-and-replay-offline-edits) gates dispatch on a confirmed checkpoint. For combined local state and queued edits, serialize both together. Use durable IDs at an idempotent receiver. |
| Widgets | Borrow ready data, stable IDs and derived row indices. Display resource phases using an enum independent of the data crate. |

The default pool starts workers on demand up to four. It keeps delayed
commands in a single deadline queue. A terminal waiting for no work can
sleep until the next input. An explicit worker limit bounds active work.
Feeds bound the volume of queued streaming data. App commands use an
unbounded queue, so a reducer should batch bursts and share pending reads.
A [prefetch queue](../building-apps.md#limit-work-during-fast-scrolling)
can also cap speculative reads. A slot follows a move-only request through
the response, which bounds completions waiting for the reducer.

A `Document` provides a common revision token for JSON and SQLite. The
JSON token retains the last encoded bytes and detects changes before
replacement. Multiple processes that need a transactional check use
SQLite. A read-only handle issues revisions that reject writes.
A migration runs in memory against the original version. It marks the
draft dirty and leaves the original revision in place for the next write.

An append-only event table supports streams whose history would be
expensive to rewrite on every edit. A SQLite transaction appends batches
and indexes channel IDs and sequence numbers. Consumers page by sequence
or tail new rows using a borrowed callback. Applications choose a retention
policy. A separate JSON Lines reader bounds total bytes and individual
records for local files and HTTP responses.

## Consequences

An application chooses its paths, credentials, retry conditions, migration
policy, and response to data conflicts. No built-in service spawns a global
background daemon or takes ownership of application shutdown. A durable
write may outlive a cancellation signal. Wait for its result before quitting.

The HTTP adapter uses the host trust store and a reusable blocking client.
SQLite uses the bundled library. The two version-specific dependency license
entries are recorded in [deny.toml](../../deny.toml) with their
[notices](../../crates/rstui-data/THIRD-PARTY-NOTICES).

See the [application guide](../building-apps.md) and
[coverage audit](../tanstack-coverage.md) for examples and scope.
