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
            && let Some((_, registered)) = registrations
                .wakers
                .iter_mut()
                .find(|(registered_id, _)| *registered_id == *id)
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
        registrations.wakers.push((next_id, replacement));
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
                registrations
                    .wakers
                    .iter()
                    .position(|(registered_id, _)| *registered_id == id)
                    .map(|index| registrations.wakers.swap_remove(index).1)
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
            std::mem::take(&mut registrations.wakers)
                .into_iter()
                .map(|(_, waker)| waker)
                .collect()
        };
        let mut fanout = PanicFanout::new();
        fanout.wake_all(wakers);
        fanout.discard_panics();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::task::Wake;
    use std::task::Waker;

    use super::TokioRuntimeShutdownState;
    use crate::timer::internal::tokio_runtime_shutdown_registration::TokioRuntimeShutdownRegistration;

    #[derive(Debug)]
    struct Counter(AtomicUsize);

    impl Wake for Counter {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn counter_waker() -> (Waker, Arc<Counter>) {
        let counter = Arc::new(Counter(AtomicUsize::new(0)));
        (Waker::from(Arc::clone(&counter)), counter)
    }

    #[test]
    fn test_shutdown_registration_wakes_and_is_idempotent() {
        let state = Arc::new(TokioRuntimeShutdownState::new());
        let mut registration = TokioRuntimeShutdownRegistration::new(Arc::clone(&state));
        let (waker, counter) = counter_waker();

        assert!(!registration.poll(&waker));
        state.signal();
        state.signal();

        assert_eq!(counter.0.load(Ordering::SeqCst), 1);
        assert!(registration.poll(&waker));
    }

    #[test]
    fn test_shutdown_registration_can_be_cancelled_and_replaced() {
        let state = Arc::new(TokioRuntimeShutdownState::new());
        let (first_waker, first_counter) = counter_waker();
        let (second_waker, second_counter) = counter_waker();
        let mut registration = TokioRuntimeShutdownRegistration::new(Arc::clone(&state));

        assert!(!registration.poll(&first_waker));
        assert!(!registration.poll(&second_waker));
        state.signal();
        assert_eq!(first_counter.0.load(Ordering::SeqCst), 0);
        assert_eq!(second_counter.0.load(Ordering::SeqCst), 1);

        let cancelled_state = Arc::new(TokioRuntimeShutdownState::new());
        let mut cancelled = TokioRuntimeShutdownRegistration::new(Arc::clone(&cancelled_state));
        let (cancelled_waker, cancelled_counter) = counter_waker();
        assert!(!cancelled.poll(&cancelled_waker));
        drop(cancelled);
        cancelled_state.signal();
        assert_eq!(cancelled_counter.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn test_shutdown_registration_is_independently_woken_after_panic() {
        let state = Arc::new(TokioRuntimeShutdownState::new());
        let panicking_waker = Waker::from(Arc::new(PanicOnWake));
        let (counting_waker, counter) = counter_waker();
        let mut panicking = TokioRuntimeShutdownRegistration::new(Arc::clone(&state));
        let mut counting = TokioRuntimeShutdownRegistration::new(Arc::clone(&state));

        assert!(!panicking.poll(&panicking_waker));
        assert!(!counting.poll(&counting_waker));
        state.signal();

        assert_eq!(counter.0.load(Ordering::SeqCst), 1);
        assert!(panicking.poll(&panicking_waker));
        assert!(counting.poll(&counting_waker));
    }

    #[test]
    fn test_shutdown_registration_race_is_not_lost() {
        let state = Arc::new(TokioRuntimeShutdownState::new());
        let (waker, counter) = counter_waker();
        let register_state = Arc::clone(&state);
        let register = std::thread::spawn(move || {
            let mut id = None;
            register_state.register(&mut id, &waker)
        });
        state.signal();
        let shutdown_won_registration = register.join().expect("registration thread should join");
        assert!(shutdown_won_registration || counter.0.load(Ordering::SeqCst) == 1);
    }

    #[derive(Debug)]
    struct PanicOnWake;

    impl Wake for PanicOnWake {
        fn wake(self: Arc<Self>) {
            panic!("intentional wake panic");
        }
    }
}
