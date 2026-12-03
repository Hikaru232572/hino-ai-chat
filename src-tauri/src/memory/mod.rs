//! Canonical memory/safety, scoped local management and lexical recall.
//! Local indexing and versioned proposal-only organization.
pub mod commands;
mod cognition;
pub(crate) mod cognition_rules;
pub mod control;
pub mod control_commands;
pub mod executor;
mod evidence;
pub(crate) mod embedding;
mod history;
pub mod history_commands;
mod index;
pub mod job_commands;
mod jobs;
mod policy;
mod privacy;
pub(crate) mod query;
mod retrieval;
pub(crate) mod remote;
pub(crate) mod remote_audit;
pub(crate) mod scheduler;
mod store;
mod time_evidence;
mod temporal;
mod types;
pub use control::*;
pub use executor::*;
pub use history::*;
pub use jobs::*;
pub use policy::*;
pub use retrieval::MemoryRetriever;
pub use scheduler::ApiMemoryExecutor;
pub use store::MemoryStore;
pub use temporal::{RecordedMemory, RevisionReason, TemporalRead};
pub use types::*;

pub(crate) const LEGACY_MEMORY_ENABLED: bool = cfg!(feature = "legacy-memory");

pub fn content_digest(text: &str) -> String {
    store::digest(text)
}
