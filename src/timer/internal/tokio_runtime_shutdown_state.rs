// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Publishes Tokio runtime shutdown to registered timer tasks.

use std::sync::Mutex;
use std::task::Waker;

use qubit_atomic::atomic::primitive::AtomicBool;

use crate::internal::PanicFanout;
use crate::timer::internal::tokio_runtime_shutdown_registrations::TokioRuntimeShutdownRegistrations;

/// Shared shutdown flag and cancellable task registrations.
#[derive(Debug)]
pub(crate) struct TokioRuntimeShutdownState {
    /// Whether the retained runtime has dropped its sentinel.
    shutdown: AtomicBool,
    /// Registrations synchronized with shutdown publication.
    registrations: Mutex<TokioRuntimeShutdownRegistrations>,
}

impl TokioRuntimeShutdownState {
    /// Creates live runtime state.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            shutdown: AtomicBool::new(false),
            registrations: Mutex::new(TokioRuntimeShutdownRegistrations::default()),
        }
    }

    /// Reports whether runtime shutdown has been published.
    #[must_use]
    #[inline]
    pub(crate) fn is_shutdown(&self) -> bool {
        self.shutdown.load()
    }

    /// Registers or replaces a task waker, returning whether shutdown won.
    ///
    /// # Parameters
    ///
    /// * `id` - Mutable identifier retained by this observer.
    /// * `waker` - Current task waker to register or replace.
    #[inline]
    pub(crate) fn register(&self, id: &mut Option<u64>, waker: &Waker) -> bool {
        let replacement = waker.clone();
        let mut registrations = self.registrations.lock().unwrap_or_else(|error| error.into_inner());
        if registrations.closed {
            return true;
        }
        if let Some(id) = id
            && let Some(registered) = registrations.wakers.get_mut(id)
        {
            if !registered.will_wake(waker) {
                let old_waker = std::mem::replace(registered, replacement);
                drop(registrations);
                drop(old_waker);
            }
            return false;
        }
        let next_id = registrations
            .next_id
            .checked_add(1)
            .expect("shutdown registration id exhausted");
        registrations.next_id = next_id;
        registrations.wakers.insert(next_id, replacement);
        *id = Some(next_id);
        false
    }

    /// Cancels a task registration when its timer future is dropped.
    ///
    /// # Parameters
    ///
    /// * `id` - Registration identity to remove, if it was registered.
    #[inline]
    pub(crate) fn cancel(&self, id: Option<u64>) {
        if let Some(id) = id {
            let waker = {
                let mut registrations = self.registrations.lock().unwrap_or_else(|error| error.into_inner());
                registrations.wakers.remove(&id)
            };
            drop(waker);
        }
    }

    /// Commits shutdown, then independently wakes every registered task.
    pub(crate) fn signal(&self) {
        let wakers: Vec<Waker> = {
            let mut registrations = self.registrations.lock().unwrap_or_else(|error| error.into_inner());
            if registrations.closed {
                return;
            }
            registrations.closed = true;
            self.shutdown.store(true);
            std::mem::take(&mut registrations.wakers).into_values().collect()
        };
        let mut fanout = PanicFanout::new();
        fanout.wake_all(wakers);
        fanout.discard_panics();
    }
}
