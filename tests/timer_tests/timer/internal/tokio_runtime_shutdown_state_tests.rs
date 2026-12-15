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

use qubit_clock::TimeError;
use qubit_clock::Timer;
use qubit_clock::TimerUnavailableError;
use qubit_clock::TokioTimer;

/// Counts a shutdown registration's actual wake independently of its result.
#[derive(Debug)]
struct WakeCounter(AtomicUsize);

impl Wake for WakeCounter {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Verifies one shutdown publication reaches every pending deadline.
#[test]
fn test_tokio_runtime_shutdown_state_notifies_all_pending_deadlines() {
    const DEADLINE_COUNT: usize = 8;

    let (runtime, mut futures) = {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .expect("retained runtime should build");
        let timer = TokioTimer::from_handle(runtime.handle().clone());
        let futures = (0..DEADLINE_COUNT)
            .map(|_| timer.after(Duration::from_secs(60)).expect("deadline should register"))
            .collect::<Vec<_>>();
        (runtime, futures)
    };

    let wake_counters = (0..DEADLINE_COUNT)
        .map(|_| Arc::new(WakeCounter(AtomicUsize::new(0))))
        .collect::<Vec<_>>();
    for (future, wake_counter) in futures.iter_mut().zip(&wake_counters) {
        let waker = Waker::from(Arc::clone(wake_counter));
        let mut context = Context::from_waker(&waker);
        assert!(matches!(Pin::as_mut(future).poll(&mut context), Poll::Pending));
    }
    drop(runtime);
    for (index, wake_counter) in wake_counters.iter().enumerate() {
        assert!(
            wake_counter.0.load(Ordering::SeqCst) > 0,
            "shutdown must wake pending observer {index}"
        );
    }

    for future in futures {
        let error = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("polling runtime should build")
            .block_on(future)
            .expect_err("dropped runtime should fail every deadline");
        assert!(matches!(
            error,
            TimeError::TimerUnavailable {
                source: TimerUnavailableError::RuntimeShuttingDown,
            },
        ));
    }
}

/// Verifies a completed future unregisters while pending futures remain wakeable.
#[test]
fn test_tokio_runtime_shutdown_does_not_wake_completed_future() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("retained runtime should build");
    let timer = TokioTimer::from_handle(runtime.handle().clone());
    let mut completed = Box::pin(
        timer
            .after(Duration::from_secs(1))
            .expect("deadline should register"),
    );
    let mut pending = Box::pin(
        timer
            .after(Duration::from_secs(60))
            .expect("deadline should register"),
    );
    let completed_counter = Arc::new(WakeCounter(AtomicUsize::new(0)));
    let pending_counter = Arc::new(WakeCounter(AtomicUsize::new(0)));
    let completed_waker = Waker::from(Arc::clone(&completed_counter));
    let pending_waker = Waker::from(Arc::clone(&pending_counter));
    let mut completed_context = Context::from_waker(&completed_waker);
    let mut pending_context = Context::from_waker(&pending_waker);

    {
        let _entered = runtime.enter();
        assert!(matches!(completed.as_mut().poll(&mut completed_context), Poll::Pending));
        assert!(matches!(pending.as_mut().poll(&mut pending_context), Poll::Pending));
    }
    runtime.block_on(tokio::time::advance(Duration::from_secs(1)));
    {
        let _entered = runtime.enter();
        assert!(matches!(
            completed.as_mut().poll(&mut completed_context),
            Poll::Ready(Ok(()))
        ));
    }
    let completed_wakes_before_shutdown = completed_counter.0.load(Ordering::SeqCst);

    drop(runtime);

    assert_eq!(
        completed_wakes_before_shutdown,
        completed_counter.0.load(Ordering::SeqCst)
    );
    assert!(pending_counter.0.load(Ordering::SeqCst) > 0);
    let error = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("polling runtime should build")
        .block_on(pending)
        .expect_err("pending deadline should report shutdown");
    assert!(matches!(
        error,
        TimeError::TimerUnavailable {
            source: TimerUnavailableError::RuntimeShuttingDown,
        },
    ));
}
