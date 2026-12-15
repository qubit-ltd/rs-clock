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
