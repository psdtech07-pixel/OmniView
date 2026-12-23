//! Opaque, strongly typed runtime identifiers.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

macro_rules! define_id {
    ($name:ident, $prefix:literal) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u64);

        impl $name {
            pub const fn from_raw(value: u64) -> Self {
                Self(value)
            }

            pub const fn get(self) -> u64 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}-{}", $prefix, self.0)
            }
        }
    };
}

define_id!(DocumentId, "doc");
define_id!(TabId, "tab");
define_id!(JobId, "job");

/// Monotonic, lock-free ID generator for runtime objects.
#[derive(Debug, Default)]
pub struct IdGenerator {
    next: AtomicU64,
}

impl IdGenerator {
    pub const fn new() -> Self {
        Self {
            next: AtomicU64::new(1),
        }
    }

    pub fn next_document_id(&self) -> DocumentId {
        DocumentId(self.next.fetch_add(1, Ordering::Relaxed))
    }

    pub fn next_tab_id(&self) -> TabId {
        TabId(self.next.fetch_add(1, Ordering::Relaxed))
    }

    pub fn next_job_id(&self) -> JobId {
        JobId(self.next.fetch_add(1, Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_distinct_monotonic_ids() {
        let ids = IdGenerator::new();
        let d1 = ids.next_document_id();
        let t1 = ids.next_tab_id();
        let j1 = ids.next_job_id();
        assert_eq!(d1.to_string(), "doc-1");
        assert_eq!(t1.to_string(), "tab-2");
        assert_eq!(j1.to_string(), "job-3");
        assert!(ids.next_document_id() > d1);
    }
}
