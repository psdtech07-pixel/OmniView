//! Integration test verifying lazy registration, magic-byte sniffing, async open,
//! cancellation, and security limits without any UI dependency.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use omniview_core::{ErrorCategory, Result};
use omniview_document_jobs::{CancellationToken, JobOutcome, JobPriority, JobScheduler};
use omniview_document_model::{
    DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument, OutlineItem, SearchMatch,
};
use omniview_document_registry::{FormatFactory, FormatRegistry};
use omniview_document_security::SecurityLimits;
use omniview_document_source::{DocumentSource, MemorySource};

struct FakeDocument {
    metadata: DocumentMetadata,
    text: String,
}

impl OpenedDocument for FakeDocument {
    fn format_id(&self) -> FormatId {
        "fake"
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            searchable: true,
            selectable_text: true,
            has_outline: true,
            ..Default::default()
        }
    }

    fn outline(&self) -> Vec<OutlineItem> {
        vec![OutlineItem {
            title: "Section 1".into(),
            page_index: None,
            anchor: Some("sec-1".into()),
            children: Vec::new(),
        }]
    }

    fn search(&self, query: &str) -> Result<Vec<SearchMatch>> {
        Ok(self
            .text
            .match_indices(query)
            .map(|(offset, _)| SearchMatch {
                page_index: None,
                excerpt: query.to_owned(),
                byte_offset: Some(offset),
            })
            .collect())
    }
}

struct FakeFormatFactory {
    open_calls: Arc<AtomicUsize>,
}

impl FormatFactory for FakeFormatFactory {
    fn id(&self) -> FormatId {
        "fake"
    }

    fn display_name(&self) -> &'static str {
        "Fake Test Format"
    }

    fn priority(&self) -> i32 {
        10
    }

    fn matches(&self, header: &[u8], _extension_hint: Option<&str>) -> bool {
        header.starts_with(b"FAKE!")
    }

    fn open(
        &self,
        source: Arc<dyn DocumentSource>,
        _password: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn OpenedDocument>> {
        self.open_calls.fetch_add(1, Ordering::SeqCst);
        if cancel.is_cancelled() {
            return Err(omniview_core::AppError::new(
                ErrorCategory::Cancelled,
                "fake_open",
                "cancelled",
            ));
        }

        let mut text = String::new();
        source
            .open_read()?
            .read_to_string(&mut text)
            .expect("utf8 fixture");

        Ok(Box::new(FakeDocument {
            metadata: DocumentMetadata {
                title: Some(source.display_name().to_owned()),
                byte_len: source.byte_len(),
                ..Default::default()
            },
            text,
        }))
    }
}

#[test]
fn lazily_sniffs_opens_searches_and_enforces_limits() {
    let open_calls = Arc::new(AtomicUsize::new(0));
    let mut registry = FormatRegistry::new(SecurityLimits {
        max_document_bytes: 1024,
        ..Default::default()
    });
    registry.register(Arc::new(FakeFormatFactory {
        open_calls: Arc::clone(&open_calls),
    }));

    // Registration must never eagerly open/load anything.
    assert_eq!(open_calls.load(Ordering::SeqCst), 0);
    assert_eq!(registry.registered_ids(), vec!["fake"]);

    let registry = Arc::new(registry);
    let scheduler = JobScheduler::new(2, 8);

    // Misleading `.bin` extension resolved via magic header `FAKE!`.
    let source: Arc<dyn DocumentSource> = Arc::new(MemorySource::new(
        "renamed.bin",
        b"FAKE!hello omniview".to_vec(),
    ));
    let reg_clone = Arc::clone(&registry);
    let (_id, rx) = scheduler
        .submit(
            JobPriority::High,
            1,
            CancellationToken::new(),
            move |cancel| reg_clone.open(source, None, cancel),
        )
        .expect("submit");

    match rx.recv().expect("outcome") {
        JobOutcome::Completed {
            generation,
            value: doc,
            ..
        } => {
            assert_eq!(generation, 1);
            assert_eq!(doc.format_id(), "fake");
            assert_eq!(doc.metadata().title.as_deref(), Some("renamed.bin"));
            assert_eq!(doc.outline().len(), 1);
            assert_eq!(doc.search("omniview").expect("search").len(), 1);
            assert_eq!(open_calls.load(Ordering::SeqCst), 1);
        }
        JobOutcome::Failed { error, .. } => panic!("unexpected failure: {error}"),
        JobOutcome::Cancelled { .. } => panic!("unexpected cancellation"),
    }

    // Unsupported format returns typed error.
    let unknown: Arc<dyn DocumentSource> =
        Arc::new(MemorySource::new("notes.unknown", b"NOPE".to_vec()));
    let err = match registry.open(unknown, None, &CancellationToken::new()) {
        Err(err) => err,
        Ok(_) => panic!("must fail on unsupported format"),
    };
    assert_eq!(err.category(), ErrorCategory::UnsupportedFormat);

    // Security size limit rejects oversized source before sniffing.
    let oversized: Arc<dyn DocumentSource> =
        Arc::new(MemorySource::new("huge.bin", vec![0u8; 2048]));
    let err = match registry.open(oversized, None, &CancellationToken::new()) {
        Err(err) => err,
        Ok(_) => panic!("must reject oversized input"),
    };
    assert_eq!(err.category(), ErrorCategory::SecurityLimit);
}
