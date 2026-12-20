//! Data and application services for rstui's message-driven runtime.
//!
//! Own state in the app, start effects in `init` or `update`, and read
//! borrowed state in `view`. The runtime runs [`rstui_runtime::Cmd`] work
//! on workers in the interactive shell and inline in the deterministic
//! [`rstui_runtime::Harness`]. Never open a file or perform HTTP in a view.
//!
//! File storage is included. Enable `sqlite` for transactional documents and history
//! and `http` for a reusable, bounded blocking client for worker commands.

pub mod channel_history;
pub mod collection;
pub mod delta;
pub mod document;
pub mod feed;
#[cfg(feature = "http")]
pub mod http;
pub mod json_lines;
pub mod link;
pub mod observer;
pub mod outbox;
pub mod pacer;
pub mod page_loader;
pub mod pages;
pub mod paths;
pub mod persisted;
pub mod prefetch;
pub mod query_graph;
pub mod reachability;
pub mod resource;
pub mod route;
pub mod router;
pub mod schedule;
#[cfg(feature = "sqlite")]
pub mod sqlite;
pub mod storage;
pub mod store;
pub mod subscription;
pub mod sync_queue;

pub use channel_history::{ChannelEntries, ChannelHistory};
pub use collection::{
    Change, Collection, EditJournal, GroupTotals, JoinByKey, Projection, SecondaryIndex, Totals,
    WriteBatch,
};
pub use document::{Document, DocumentRevision};
pub use feed::{Drained, Feed, FeedState};
#[cfg(feature = "http")]
pub use http::HttpClient;
pub use json_lines::JsonLines;
pub use link::{LinkError, RouteLink};
pub use observer::QueryObserver;
pub use outbox::{DeliveryReply, DeliveryRequest, DurableOutbox, EnqueueError, Mutation, Outbox};
pub use pacer::{Pace, PacedJob, Pacer, PacerStats, RetryState, WorkTicket};
pub use page_loader::{PageChange, PageJob, PageLoader, PageReply, PageTarget};
pub use pages::{Page, PageShift, Pages};
pub use paths::AppDir;
pub use persisted::{Persisted, SaveReply, SaveRequest, SaveStatus};
pub use prefetch::PrefetchQueue;
pub use query_graph::{QueryGraph, QueryGraphError, QueryStep};
pub use reachability::{ConnectionState, Contact, ContactTicket, Reachability};
pub use resource::{
    Busy, CachePolicy, CacheSnapshot, CacheStats, CacheTime, Cancellation, Fetch, Hydration,
    QueryInfo, Reply, Request, Resource, ResourceCache, Retry,
};
pub use route::{Location, RouteStack};
pub use router::{Guard, Navigation, RouteAction, RouteTicket, Router};
pub use schedule::{Batcher, Debounce, RateLimit};
/// JSON types and codecs used by document migrations and request bodies.
pub use serde_json as json;
#[cfg(feature = "sqlite")]
pub use sqlite::{HistoryCursor, HistoryEntry, HistoryTail, HistoryWriter, SqliteStore};
pub use storage::{DataError, JsonFile};
pub use store::{Revision, Selector, Store};
pub use subscription::{Derived, SourceChange, Subscription};

pub use sync_queue::{
    CheckpointFailure, DiscardPermit, SyncFailure, SyncOutcome, SyncQueue, SyncReply, SyncWork,
};
