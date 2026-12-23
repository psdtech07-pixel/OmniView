//! Bounded background job execution with priorities, cancellation, and panic containment.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use omniview_core::{AppError, ErrorCategory, IdGenerator, JobId, Result};

/// Cooperative cancellation token shared between UI tabs and worker tasks.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Relative scheduling priority for queued background work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JobPriority {
    Low = 0,
    Normal = 1,
    High = 2,
}

/// Lifecycle outcome delivered back to the caller.
#[derive(Debug)]
pub enum JobOutcome<T> {
    Completed {
        job_id: JobId,
        generation: u64,
        value: T,
    },
    Failed {
        job_id: JobId,
        generation: u64,
        error: AppError,
    },
    Cancelled {
        job_id: JobId,
        generation: u64,
    },
}

type BoxedTask = Box<dyn FnOnce() + Send + 'static>;

struct QueuedTask {
    priority: JobPriority,
    work: BoxedTask,
}

struct SchedulerState {
    queue: VecDeque<QueuedTask>,
    shutdown: bool,
    max_queued: usize,
}

/// Bounded worker thread pool that keeps heavy document work off the GPUI UI thread.
pub struct JobScheduler {
    ids: IdGenerator,
    shared: Arc<(Mutex<SchedulerState>, Condvar)>,
    workers: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for JobScheduler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobScheduler")
            .field("workers", &self.workers.len())
            .finish_non_exhaustive()
    }
}

impl JobScheduler {
    /// Creates a scheduler with `worker_count` threads and a hard queue limit (`max_queued`).
    pub fn new(worker_count: usize, max_queued: usize) -> Self {
        let worker_count = worker_count.max(1);
        let max_queued = max_queued.max(1);
        let shared = Arc::new((
            Mutex::new(SchedulerState {
                queue: VecDeque::new(),
                shutdown: false,
                max_queued,
            }),
            Condvar::new(),
        ));

        let mut workers = Vec::with_capacity(worker_count);
        for index in 0..worker_count {
            let shared_clone = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name(format!("omniview-worker-{index}"))
                .spawn(move || worker_loop(shared_clone))
                .expect("spawn omniview worker thread");
            workers.push(handle);
        }

        Self {
            ids: IdGenerator::new(),
            shared,
            workers,
        }
    }

    /// Submits a cancellable job returning a receiver for its [`JobOutcome`].
    pub fn submit<T, F>(
        &self,
        priority: JobPriority,
        generation: u64,
        cancel: CancellationToken,
        task: F,
    ) -> Result<(JobId, Receiver<JobOutcome<T>>)>
    where
        T: Send + 'static,
        F: FnOnce(&CancellationToken) -> Result<T> + Send + 'static,
    {
        let job_id = self.ids.next_job_id();
        let (tx, rx): (Sender<JobOutcome<T>>, Receiver<JobOutcome<T>>) = mpsc::channel();

        let boxed: BoxedTask = Box::new(move || {
            if cancel.is_cancelled() {
                let _ = tx.send(JobOutcome::Cancelled { job_id, generation });
                return;
            }

            let result = catch_unwind(AssertUnwindSafe(|| task(&cancel)));
            let outcome = match result {
                Ok(Ok(value)) => {
                    if cancel.is_cancelled() {
                        JobOutcome::Cancelled { job_id, generation }
                    } else {
                        JobOutcome::Completed {
                            job_id,
                            generation,
                            value,
                        }
                    }
                }
                Ok(Err(error)) => {
                    if cancel.is_cancelled() || error.category() == ErrorCategory::Cancelled {
                        JobOutcome::Cancelled { job_id, generation }
                    } else {
                        JobOutcome::Failed {
                            job_id,
                            generation,
                            error,
                        }
                    }
                }
                Err(_) => JobOutcome::Failed {
                    job_id,
                    generation,
                    error: AppError::new(
                        ErrorCategory::Internal,
                        "background_job",
                        "worker task panicked and was contained safely",
                    ),
                },
            };
            let _ = tx.send(outcome);
        });

        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().map_err(|_| {
            AppError::new(
                ErrorCategory::Internal,
                "submit_job",
                "job scheduler lock poisoned",
            )
        })?;
        if state.shutdown {
            return Err(AppError::new(
                ErrorCategory::Cancelled,
                "submit_job",
                "job scheduler is shutting down",
            ));
        }
        if state.queue.len() >= state.max_queued {
            return Err(AppError::new(
                ErrorCategory::SecurityLimit,
                "submit_job",
                "background job queue is full",
            )
            .with_next_step("Wait for active document tasks to finish."));
        }

        // Insert keeping highest-priority jobs toward the front.
        let pos = state
            .queue
            .iter()
            .position(|entry| entry.priority < priority)
            .unwrap_or(state.queue.len());
        state.queue.insert(
            pos,
            QueuedTask {
                priority,
                work: boxed,
            },
        );
        cvar.notify_one();

        Ok((job_id, rx))
    }
}

impl Drop for JobScheduler {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            state.queue.clear();
            cvar.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(shared: Arc<(Mutex<SchedulerState>, Condvar)>) {
    let (lock, cvar) = &*shared;
    loop {
        let work = {
            let Ok(mut state) = lock.lock() else {
                return;
            };
            while state.queue.is_empty() && !state.shutdown {
                state = match cvar.wait(state) {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
            }
            if state.shutdown {
                return;
            }
            state.queue.pop_front().map(|entry| entry.work)
        };

        if let Some(work) = work {
            work();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_job_and_respects_cancellation_and_panic_containment() {
        let scheduler = JobScheduler::new(2, 16);

        let token = CancellationToken::new();
        let (_id, rx) = scheduler
            .submit(JobPriority::High, 7, token, |_cancel| Ok(42usize))
            .expect("submit");
        match rx.recv().expect("outcome") {
            JobOutcome::Completed {
                generation, value, ..
            } => {
                assert_eq!(generation, 7);
                assert_eq!(value, 42);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        // Pre-cancelled job never produces Completed.
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let (_id, rx) = scheduler
            .submit(JobPriority::Normal, 8, cancelled, |_| Ok(1usize))
            .expect("submit cancelled");
        assert!(matches!(
            rx.recv().expect("outcome"),
            JobOutcome::Cancelled { generation: 8, .. }
        ));

        // Panic is safely contained as an Internal error.
        let (_id, rx) = scheduler
            .submit(
                JobPriority::Low,
                9,
                CancellationToken::new(),
                |_| -> Result<()> {
                    panic!("simulated hostile crash");
                },
            )
            .expect("submit panic");
        match rx.recv().expect("outcome") {
            JobOutcome::Failed {
                generation, error, ..
            } => {
                assert_eq!(generation, 9);
                assert_eq!(error.category(), ErrorCategory::Internal);
            }
            other => panic!("expected Failed outcome, got {other:?}"),
        }
    }
}
