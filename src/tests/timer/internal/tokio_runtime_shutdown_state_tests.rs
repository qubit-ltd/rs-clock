// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Poll;
use std::task::Wake;
use std::task::Waker;
use std::time::Duration;

use crate::timer::internal::tokio_runtime_liveness::TokioRuntimeLiveness;
use crate::timer::internal::tokio_runtime_shutdown_registration::TokioRuntimeShutdownRegistration;
use crate::timer::internal::tokio_runtime_shutdown_state::TokioRuntimeShutdownState;
use crate::timer::internal::tokio_timer_future::TokioTimerFuture;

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

#[test]
fn test_shutdown_registration_batch_cancellation_uses_id_lookup() {
    const REGISTRATION_COUNTS: [usize; 3] = [256, 1_024, 4_096];

    for count in REGISTRATION_COUNTS {
        let state = Arc::new(TokioRuntimeShutdownState::new());
        let mut registrations = (0..count)
            .map(|_| TokioRuntimeShutdownRegistration::new(Arc::clone(&state)))
            .collect::<Vec<_>>();
        let (waker, _) = counter_waker();
        for registration in &mut registrations {
            assert!(!registration.poll(&waker));
        }
        let (replacement_waker, _) = counter_waker();
        for registration in registrations.iter_mut().rev() {
            assert!(!registration.poll(&replacement_waker));
        }
        for registration in registrations.iter_mut().rev() {
            drop(std::mem::replace(
                registration,
                TokioRuntimeShutdownRegistration::new(Arc::clone(&state)),
            ));
        }
        state.signal();
        assert!(state.is_shutdown());
    }
}

#[test]
fn test_timer_future_shutdown_wakes_across_two_runtimes() {
    let runtime_a = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("runtime A should build");
    let runtime_b = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("runtime B should build");
    let (liveness_b, release_notification) = TokioRuntimeLiveness::new();
    let liveness_b = Arc::new(liveness_b);
    {
        let _entered = runtime_b.enter();
        liveness_b.start(release_notification);
    }
    let sleep = {
        let _entered = runtime_a.enter();
        tokio::time::sleep_until(tokio::time::Instant::now() + Duration::from_secs(60))
    };
    let mut future = Box::pin(TokioTimerFuture::new(sleep, liveness_b));
    let (waker, counter) = counter_waker();
    let mut context = Context::from_waker(&waker);
    {
        let _entered = runtime_a.enter();
        assert!(matches!(Pin::as_mut(&mut future).poll(&mut context), Poll::Pending));
    }
    assert_eq!(
        0,
        counter.0.load(Ordering::SeqCst),
        "pending poll must not wake the task"
    );
    let native_time_before_shutdown = {
        let _entered = runtime_a.enter();
        tokio::time::Instant::now()
    };

    drop(runtime_b);

    assert_eq!(
        native_time_before_shutdown,
        {
            let _entered = runtime_a.enter();
            tokio::time::Instant::now()
        },
    );
    assert!(counter.0.load(Ordering::SeqCst) > 0, "B shutdown must wake the timer future");
    let result = {
        let _entered = runtime_a.enter();
        Pin::as_mut(&mut future).poll(&mut context)
    };
    assert!(matches!(
        result,
        Poll::Ready(Err(crate::TimeError::TimerUnavailable {
            source: crate::TimerUnavailableError::RuntimeShuttingDown,
        }))
    ));
}

#[derive(Debug)]
struct PanicOnWake;

impl Wake for PanicOnWake {
    fn wake(self: Arc<Self>) {
        panic!("intentional wake panic");
    }
}
