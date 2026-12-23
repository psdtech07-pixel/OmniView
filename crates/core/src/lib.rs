//! UI-independent core primitives for OmniView.

pub mod error;
pub mod ids;
pub mod logging;

pub use error::{AppError, ErrorCategory, Result};
pub use ids::{DocumentId, IdGenerator, JobId, TabId};
pub use logging::{LogEvent, redact_path, redact_secret};
