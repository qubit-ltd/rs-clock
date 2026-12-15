// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Defines cancellable observer registrations for Tokio runtime shutdown.

use std::sync::Arc;
use std::task::Waker;

use crate::timer::internal::tokio_runtime_shutdown_state::TokioRuntimeShutdownState;

/// Cancellable task registration for one timer future.
#[derive(Debug)]
pub(crate) struct TokioRuntimeShutdownRegistration {
    /// Shared shutdown state.
    state: Arc<TokioRuntimeShutdownState>,
    /// Current registration identifier, if polled while live.
    id: Option<u64>,
}

impl TokioRuntimeShutdownRegistration {
    /// Creates an unregistered shutdown observer.
    ///
    /// # Parameters
    ///
    /// * `state` - Shared shutdown state observed by this timer.
    #[must_use]
    pub(crate) fn new(state: Arc<TokioRuntimeShutdownState>) -> Self {
        Self { state, id: None }
    }

    /// Registers the current task or reports already committed shutdown.
    ///
    /// # Parameters
    ///
    /// * `waker` - Current task waker to register or replace.
    ///
    /// # Returns
    ///
    /// `true` when shutdown has already committed.
    #[inline]
    pub(crate) fn poll(&mut self, waker: &Waker) -> bool {
        self.state.register(&mut self.id, waker)
    }

    /// Removes this observer while retaining the shared shutdown state.
    #[inline]
    pub(crate) fn unregister(&mut self) {
        self.state.cancel(self.id.take());
    }
}

impl Drop for TokioRuntimeShutdownRegistration {
    /// Cancels this observer's registered waker.
    fn drop(&mut self) {
        self.unregister();
    }
}
