//! Shared storage, privacy validation and local history indexing.
mod cognition;
pub(crate) mod cognition_rules;
mod evidence;
pub(crate) mod embedding;
mod history;
pub mod history_commands;
mod index;
mod privacy;
mod retrieval;
pub(crate) mod remote;
pub(crate) mod remote_audit;
mod store;
mod temporal;
mod types;
pub use history::*;
pub use retrieval::MemoryRetriever;
pub use store::MemoryStore;
pub use temporal::{RecordedMemory, RevisionReason, TemporalRead};
pub use types::*;

pub fn content_digest(text: &str) -> String {
    store::digest(text)
}
