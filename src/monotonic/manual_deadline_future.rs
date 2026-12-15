// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Defines a future that observes the next manual deadline registration.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Context;
use std::task::Poll;

use crate::ManualMonotonicClock;
use crate::MonotonicInstant;
use crate::internal::PanicFanout;

/// A future that observes a manual clock's earliest active future deadline.
///
/// The observer is registered when the future is created, before its first
/// poll, so later waiter registration can wake the observing task. Each poll
/// reads current waiter state: it returns the earliest deadline strictly after
/// the current manual time, or remains pending when no such deadline exists.
/// It does not retain a cancelled waiter or a deadline that has become due.
/// Dropping an incomplete future unregisters the observer from the clock.
///
/// The ready value is a point-in-time observation and remains available on
/// later polls if destroying a Waker unwinds during the completing poll. Prefer
/// [`ManualMonotonicClock::advance_to_next_deadline`] when the next operation
/// must select and advance to the current earliest deadline atomically.
///
/// # Examples
///
/// Observe a registered manual timer deadline before advancing the clock:
///
/// ```
/// use qubit_clock::{ManualDeadlineFuture, ManualMonotonicClock, MonotonicClock, Timer};
/// use std::time::Duration;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let clock = ManualMonotonicClock::new_shared();
/// let timer = clock.new_timer();
/// let task = tokio::spawn(async move {
///     timer
///         .after(Duration::from_secs(5))
///         .expect("timer deadline should register")
///         .await
///         .expect("timer should complete");
/// });
///
/// let deadline: ManualDeadlineFuture = clock.wait_for_next_deadline_async();
/// let observed = deadline.await;
/// assert_eq!(Duration::from_secs(5), observed.elapsed_since_origin());
/// let reached = clock
///     .advance_to_next_deadline()
///     .expect("the observed waiter should remain active");
/// assert_eq!(observed, reached);
/// task.await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct ManualDeadlineFuture {
    /// Manual clock whose deadline registrations are observed.
    clock: Arc<ManualMonotonicClock>,
    /// Identifier of the registered deadline observer.
    observer_id: Option<u64>,
    /// Deadline selected before completion, retained if retiring its Waker
    /// panics.
    completed_deadline: Option<MonotonicInstant>,
}

impl ManualDeadlineFuture {
    /// Creates a deadline observer for `clock`.
    ///
    /// # Parameters
    ///
    /// * `clock` - Manual clock whose waiter deadlines are observed.
    ///
    /// # Returns
    ///
    /// A future whose observer is registered before this method returns.
    ///
    /// # Panics
    ///
    /// Panics when the observer identifier space is exhausted.
    #[must_use]
    #[inline]
    pub(crate) fn new(clock: Arc<ManualMonotonicClock>) -> Self {
        let observer_id = clock.register_deadline_observer();
        Self {
            clock,
            observer_id: Some(observer_id),
            completed_deadline: None,
        }
    }
}

impl Future for ManualDeadlineFuture {
    /// The earliest active future deadline observed when this future completes.
    type Output = MonotonicInstant;

    /// Polls for the earliest currently active future deadline.
    ///
    /// # Parameters
    ///
    /// * `context` - Task context whose waker replaces any prior registration.
    ///
    /// # Returns
    ///
    /// [`Poll::Ready`] with the earliest current future deadline, otherwise
    /// [`Poll::Pending`].
    ///
    /// # Panics
    ///
    /// Panics if the observer registration is unexpectedly missing or if
    /// destroying a replaced custom task waker panics.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let Some(observer_id) = this.observer_id else {
            return Poll::Ready(this.completed_deadline.expect("completed deadline must be retained"));
        };
        let (result, retired_waker, candidate) = this.clock.poll_deadline_observer(observer_id, context);
        if let Poll::Ready(deadline) = result {
            this.observer_id = None;
            this.completed_deadline = Some(deadline);
            let mut fanout = PanicFanout::new();
            fanout.drop_all(retired_waker.into_iter().chain(candidate).collect());
            fanout.resume_first_panic();
            Poll::Ready(deadline)
        } else {
            let mut fanout = PanicFanout::new();
            fanout.drop_all(retired_waker.into_iter().chain(candidate).collect());
            fanout.resume_first_panic();
            result
        }
    }
}

impl Drop for ManualDeadlineFuture {
    /// Unregisters an incomplete deadline observer.
    ///
    /// # Panics
    ///
    /// Panics if destroying the observer's custom task waker panics.
    #[inline]
    fn drop(&mut self) {
        if let Some(observer_id) = self.observer_id.take() {
            self.clock.unregister_waiter_observer(observer_id);
        }
    }
}
