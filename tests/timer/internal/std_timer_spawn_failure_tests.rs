// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

#[cfg(coverage)]
use std::sync::Arc;
#[cfg(coverage)]
use std::task::Context;
#[cfg(coverage)]
use std::task::Poll;
#[cfg(coverage)]
use std::task::Wake;
#[cfg(coverage)]
use std::task::Waker;
#[cfg(coverage)]
use std::thread;
#[cfg(coverage)]
use std::time::Duration;
#[cfg(coverage)]
use std::time::Instant;

#[cfg(coverage)]
use qubit_clock::StdMonotonicClock;
#[cfg(coverage)]
use qubit_clock::StdTimer;
#[cfg(coverage)]
use qubit_clock::TimeError;
#[cfg(coverage)]
use qubit_clock::Timer;
#[cfg(coverage)]
use qubit_clock::TimerUnavailableError;
#[cfg(coverage)]
use qubit_clock::fail_next_std_timer_worker_spawn;
#[cfg(coverage)]
use qubit_clock::reset_std_timer_worker_notification_count;
#[cfg(coverage)]
use qubit_clock::std_timer_worker_notification_count;

#[cfg(coverage)]
const COMPLETION_GUARD: Duration = Duration::from_secs(3);

#[cfg(coverage)]
struct ThreadUnparker(thread::Thread);

#[cfg(coverage)]
impl Wake for ThreadUnparker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

#[cfg(coverage)]
fn poll_until_ready(mut future: qubit_clock::TimerFuture) {
    let waker = Waker::from(Arc::new(ThreadUnparker(thread::current())));
    let mut context = Context::from_waker(&waker);
    let deadline = Instant::now() + COMPLETION_GUARD;
    loop {
        if let Poll::Ready(result) = future.as_mut().poll(&mut context) {
            result.expect("replacement worker should complete registered timer");
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "replacement worker timed out");
        thread::park_timeout(remaining);
    }
}

/// Verifies native worker-spawn failure preserves its source, rolls back the
/// attempted registration, and permits a later worker startup.
#[cfg(coverage)]
#[test]
fn test_std_timer_worker_spawn_failure_rolls_back_and_preserves_source() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
    fail_next_std_timer_worker_spawn();

    let error = match timer.after(Duration::from_secs(1)) {
        Ok(_) => panic!("injected worker spawn should fail"),
        Err(error) => error,
    };
    match error {
        TimeError::TimerUnavailable {
            source: TimerUnavailableError::WorkerThreadSpawnFailed { source },
        } => {
            assert_eq!(source.kind(), std::io::ErrorKind::Other);
            assert_eq!(source.to_string(), "injected standard Timer worker spawn failure",);
        }
        other => panic!("expected worker spawn failure, got {other}"),
    }

    let anchor = timer
        .after(Duration::from_secs(3))
        .expect("later anchor should start replacement worker");
    reset_std_timer_worker_notification_count();
    let probe = timer
        .after(Duration::from_secs(2))
        .expect("earlier probe should register");
    assert_eq!(1, std_timer_worker_notification_count());
    poll_until_ready(probe);
    drop(anchor);
}
