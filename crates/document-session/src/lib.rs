//! Atomic workspace session persistence, recent files, and favorites store.

pub mod session;
pub mod store;

pub use session::{
    SESSION_SCHEMA_VERSION, SessionSnapshot, SessionTab, load_session, save_session_atomic,
};
pub use store::{HistoryEntry, HistoryStore, ReadingPosition};
