// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::future::Future;
use std::process::Command;
use std::sync::Arc;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;
use std::time::Duration;

use qubit_clock::ManualMonotonicClock;
use qubit_clock::MonotonicClock;
use qubit_clock::MonotonicInstant;
use qubit_clock::TimeError;
use qubit_clock::Timer;
use qubit_clock::TimerUnavailableError;
use qubit_clock::TokioMonotonicClock;
use qubit_clock::TokioRuntimeError;
use qubit_clock::TokioTimer;

/// Environment flag selecting the isolated runtime-shutdown child path.
const TOKIO_SHUTDOWN_CHILD: &str = "QUBIT_CLOCK_TOKIO_SHUTDOWN_CHILD";

/// Exact integration-test path executed in the isolated child process.
const TOKIO_SHUTDOWN_TEST: &str = concat!(
    "timer::tokio_timer_tests::",
    "test_tokio_timer_reports_retained_runtime_shutdown_without_panicking",
);

/// Environment flag selecting post-shutdown registration in an isolated child.
const TOKIO_POST_SHUTDOWN_REGISTRATION_CHILD: &str = "QUBIT_CLOCK_TOKIO_POST_SHUTDOWN_REGISTRATION_CHILD";

/// Exact post-shutdown registration test path executed in the isolated child.
const TOKIO_POST_SHUTDOWN_REGISTRATION_TEST: &str = concat!(
    "timer::tokio_timer_tests::",
    "test_tokio_timer_registers_after_retained_runtime_shutdown_without_panicking",
);

/// Runs one runtime-shutdown case in an isolated child process.
///
/// # Parameters
///
/// * `child_variable` - Environment variable selecting the child path.
/// * `test_path` - Exact integration-test path executed in the child.
///
/// # Returns
///
/// `true` after the parent validates its child, or `false` inside that child.
///
/// # Panics
///
/// Panics when the child cannot start, fails, or invokes Tokio's shutdown panic
/// hook.
fn run_isolated_shutdown_test(child_variable: &str, test_path: &str) -> bool {
    if std::env::var_os(child_variable).is_some() {
        return false;
    }
    let output = Command::new(std::env::current_exe().expect("current test executable should exist"))
        .args(["--exact", test_path, "--nocapture"])
        .env(child_variable, "1")
        .output()
        .expect("isolated shutdown test should start");
    assert!(
        output.status.success(),
        "isolated shutdown test should pass: {}",
        String::from_utf8_lossy(&output.stderr),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("A Tokio 1.x context was found, but it is being shutdown."),
        "runtime shutdown must not invoke the panic hook: {stderr}",
    );
    true
}

#[tokio::test(start_paused = true)]
async fn test_tokio_timer_fixes_deadline_before_first_poll() {
    let clock = TokioMonotonicClock::current();
    let timer = TokioTimer::from_clock(&clock);
    let future = timer
        .after(Duration::from_secs(8))
        .expect("Tokio deadline should register");

    let mut future = future;
    tokio::time::advance(Duration::from_secs(7)).await;
    assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(matches!(poll_once(future.as_mut()), Poll::Ready(Ok(()))));
}

/// Verifies Tokio's first poll may remain pending until its rounded tick.
#[tokio::test(start_paused = true)]
async fn test_tokio_timer_first_poll_waits_for_rounded_native_tick() {
    let timer = TokioTimer::current();
    let mut future = timer
        .after(Duration::from_secs(10) + Duration::from_nanos(1))
        .expect("sub-millisecond deadline should register");

    tokio::time::advance(Duration::from_secs(10) + Duration::from_nanos(1)).await;
    assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(matches!(poll_once(future.as_mut()), Poll::Ready(Ok(()))));
}

/// Rejects deadlines beyond Tokio's safe wheel range and checks its boundary.
#[tokio::test(start_paused = true)]
async fn test_tokio_timer_does_not_fire_before_saturated_deadline() {
    let timer = TokioTimer::current();
    let clock = timer.clock();
    let now = clock.now();
    let safe_duration = Duration::from_millis(u64::MAX - 2);
    let first_saturated_duration = safe_duration + Duration::from_nanos(1);
    let beyond_wheel_duration = Duration::from_millis(u64::MAX);

    for duration in [first_saturated_duration, beyond_wheel_duration] {
        let deadline = MonotonicInstant::new(now.domain(), now.elapsed_since_origin() + duration);
        assert!(matches!(timer.after(duration), Err(TimeError::InstantOverflow)));
        assert!(matches!(timer.at(deadline), Err(TimeError::InstantOverflow)));
    }

    let deadline = MonotonicInstant::new(now.domain(), now.elapsed_since_origin() + safe_duration);
    let mut future = timer.at(deadline).expect("the safe wheel limit should register");
    tokio::time::advance(Duration::from_millis(u64::MAX - 3)).await;
    assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(matches!(poll_once(future.as_mut()), Poll::Ready(Ok(()))));
}

/// Polls one timer future without allowing the executor to advance time.
fn poll_once<F>(future: std::pin::Pin<&mut F>) -> Poll<F::Output>
where
    F: Future + ?Sized,
{
    let mut context = Context::from_waker(Waker::noop());
    future.poll(&mut context)
}

/// Verifies that relative deadline overflow remains a structured time error.
#[tokio::test]
async fn test_tokio_timer_after_reports_duration_overflow() {
    let timer = TokioTimer::current();

    assert!(matches!(timer.after(Duration::MAX), Err(TimeError::InstantOverflow),));
}

/// Verifies that Tokio's deadline rounding headroom is checked at registration.
#[tokio::test(start_paused = true)]
async fn test_tokio_timer_rejects_rounding_overflow_at_registration() {
    let timer = TokioTimer::current();
    let clock = timer.clock();
    let native_now = tokio::time::Instant::now();
    let clock_now = clock.now();
    let mut low = 0_u128;
    let mut high = Duration::MAX.as_nanos();
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        let candidate = Duration::new((middle / 1_000_000_000) as u64, (middle % 1_000_000_000) as u32);
        if native_now.checked_add(candidate).is_some() {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let native_max = Duration::new((low / 1_000_000_000) as u64, (low % 1_000_000_000) as u32);
    let unsafe_offset = native_max - Duration::from_nanos(999_998);
    assert!(native_now.checked_add(unsafe_offset).is_some());
    assert!(
        native_now
            .checked_add(unsafe_offset + Duration::from_nanos(999_999))
            .is_none()
    );
    let unsafe_deadline = MonotonicInstant::new(clock_now.domain(), clock_now.elapsed_since_origin() + unsafe_offset);

    assert!(matches!(timer.at(unsafe_deadline), Err(TimeError::InstantOverflow)));
    assert!(matches!(timer.after(unsafe_offset), Err(TimeError::InstantOverflow)));
    // Linux Instant has roughly 9.22e18 seconds of remaining range, far beyond
    // Tokio 1.54.2's u64::MAX - 2ms wheel limit (~1.84e16 seconds).
    // Registration enforces that wheel limit to prevent silent saturation and
    // early readiness; on platforms with a narrower Instant range, the
    // 999_999ns rounding margin remains the governing boundary.
    let safe_offset = (native_max - Duration::from_nanos(999_999)).min(Duration::from_millis(u64::MAX - 2));
    assert!(
        native_now
            .checked_add(safe_offset + Duration::from_nanos(999_999))
            .is_some()
    );
    let safe_deadline = MonotonicInstant::new(clock_now.domain(), clock_now.elapsed_since_origin() + safe_offset);
    assert!(timer.at(safe_deadline).is_ok());
    assert!(timer.after(safe_offset).is_ok());
}

/// Verifies very large representable durations remain pending before expiry.
#[tokio::test]
async fn test_tokio_timer_large_duration_remains_pending() {
    let timer = TokioTimer::current();
    let cap = Duration::from_millis(i64::MAX as u64);
    let mut at_large_duration = timer.after(cap).expect("large duration should register");
    let mut above_large_duration = timer
        .after(cap + Duration::from_millis(1))
        .expect("slightly larger duration should register");

    assert!(matches!(poll_once(at_large_duration.as_mut()), Poll::Pending));
    assert!(matches!(poll_once(above_large_duration.as_mut()), Poll::Pending));
}

/// Verifies that fallible timer construction reports a missing runtime.
#[test]
fn test_tokio_timer_try_current_reports_missing_runtime() {
    assert!(matches!(
        TokioTimer::try_current(),
        Err(TokioRuntimeError::NotEntered { .. }),
    ));
}

/// Verifies that infallible timer construction rejects a missing runtime.
#[test]
#[should_panic(expected = "cannot create Tokio timer")]
fn test_tokio_timer_current_panics_outside_runtime() {
    let _ = TokioTimer::current();
}

/// Verifies that fallible timer construction allocates a new clock domain.
#[tokio::test]
async fn test_tokio_timer_try_current_creates_independent_timer() {
    let timer = TokioTimer::try_current().expect("entered runtime should create a Tokio timer");
    let other = TokioTimer::current();

    assert_ne!(timer.clock().now().domain(), other.clock().now().domain());
}

/// Verifies that a future deadline can be registered without an ambient
/// runtime and is driven by the retained handle.
#[test]
fn test_tokio_timer_registers_future_deadline_outside_runtime() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("runtime should build");
    let timer = TokioTimer::from_handle(runtime.handle().clone());
    let future = timer
        .after(Duration::from_secs(1))
        .expect("future deadline should register outside the runtime");

    runtime.block_on(async {
        tokio::time::advance(Duration::from_secs(1)).await;
        let mut future = future;
        assert!(matches!(poll_once(future.as_mut()), Poll::Ready(Ok(()))));
    });
}

/// Verifies that relative reached deadlines need no ambient runtime.
#[test]
fn test_tokio_timer_after_zero_succeeds_outside_runtime() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime should build");
    let timer = TokioTimer::from_handle(runtime.handle().clone());
    let future = timer
        .after(Duration::ZERO)
        .expect("zero delay should be ready without a time driver");

    runtime.block_on(future).expect("reached Tokio timer should complete");
}

/// Verifies that Arc delegation preserves retained-runtime registration.
#[test]
fn test_tokio_timer_arc_after_uses_retained_runtime() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime should build");
    let timer: Arc<dyn Timer> = Arc::new(TokioTimer::from_handle(runtime.handle().clone()));
    let future = timer
        .after(Duration::ZERO)
        .expect("Arc timer should register through its retained runtime");

    runtime.block_on(future).expect("Arc Tokio timer should complete");
}

/// Verifies that Box delegation preserves retained-runtime registration.
#[test]
fn test_tokio_timer_box_after_uses_retained_runtime() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime should build");
    let timer: Box<dyn Timer> = Box::new(TokioTimer::from_handle(runtime.handle().clone()));
    let future = timer
        .after(Duration::ZERO)
        .expect("boxed timer should register through its retained runtime");

    runtime.block_on(future).expect("boxed Tokio timer should complete");
}

#[test]
fn test_tokio_timer_reports_disabled_time_driver_at_registration() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime should build");
    let timer = TokioTimer::from_handle(runtime.handle().clone());

    assert!(matches!(
        timer.after(Duration::from_secs(1)),
        Err(TimeError::TimerUnavailable {
            source: TimerUnavailableError::TimeDriverDisabled,
        }),
    ));
}

/// Verifies that reached deadlines do not require a Tokio time driver.
#[test]
fn test_tokio_timer_reached_deadline_needs_no_time_driver() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime should build");
    let timer = TokioTimer::from_handle(runtime.handle().clone());
    let deadline = timer.clock().now();
    let future = timer
        .at(deadline)
        .expect("reached deadline should be immediately ready");

    runtime.block_on(future).expect("reached Tokio timer should complete");
}

/// Verifies that native overflow is reported before Tokio runtime validation.
#[test]
fn test_tokio_timer_reports_native_instant_overflow() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("runtime should build");
    let (timer, deadline) = runtime.block_on(async {
        let clock = TokioMonotonicClock::current();
        let deadline = MonotonicInstant::new(clock.now().domain(), Duration::MAX);
        (TokioTimer::from_clock(&clock), deadline)
    });

    let error = match timer.at(deadline) {
        Ok(_) => panic!("overflowing native deadline should fail"),
        Err(error) => error,
    };

    assert!(matches!(error, TimeError::InstantOverflow));
}

#[tokio::test]
async fn test_tokio_timer_returns_ready_future_for_reached_deadline() {
    let clock = TokioMonotonicClock::current();
    let timer = TokioTimer::from_clock(&clock);
    let deadline = clock.now();
    let future = timer
        .at(deadline)
        .expect("reached deadline should register successfully");

    let mut future = future;
    assert!(matches!(poll_once(future.as_mut()), Poll::Ready(Ok(()))));
}

#[tokio::test]
async fn test_tokio_timer_rejects_foreign_deadline_immediately() {
    let clock = TokioMonotonicClock::current();
    let timer = TokioTimer::from_clock(&clock);
    let foreign = ManualMonotonicClock::new().now();
    let expected = clock.now().domain();

    let error = match timer.at(foreign) {
        Ok(_) => panic!("foreign deadline should fail at registration"),
        Err(error) => error,
    };

    let TimeError::ClockDomainMismatch {
        expected: actual_expected,
        actual,
    } = error
    else {
        panic!("foreign deadline should report a domain mismatch");
    };
    assert_eq!(expected, actual_expected);
    assert_eq!(foreign.domain(), actual);
}

#[tokio::test]
async fn test_tokio_timer_retains_domain_after_source_is_dropped() {
    let (timer, domain) = {
        let clock = TokioMonotonicClock::current();
        let domain = clock.now().domain();
        (TokioTimer::from_clock(&clock), domain)
    };

    assert_eq!(domain, timer.clock().now().domain());
}

/// Verifies that the retained runtime, rather than the polling runtime, drives
/// a future deadline.
#[test]
fn test_tokio_timer_future_is_driven_by_retained_runtime() {
    let target = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("target runtime should build");
    let polling = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("polling runtime should build");
    let timer = TokioTimer::from_handle(target.handle().clone());
    let mut future = timer
        .after(Duration::from_secs(5))
        .expect("future deadline should register on the retained runtime");

    let completed = polling.block_on(async {
        tokio::select! {
            result = &mut future => {
                result.expect("retained-runtime timer should complete");
                true
            },
            () = tokio::time::sleep(Duration::from_secs(1)) => false,
        }
    });
    assert!(!completed, "advancing the polling runtime must not fire it");

    target.block_on(tokio::time::advance(Duration::from_secs(5)));
    polling
        .block_on(future)
        .expect("retained-runtime timer should complete");
}

/// Verifies runtime shutdown becomes a structured error without invoking the
/// process panic hook.
#[test]
fn test_tokio_timer_reports_retained_runtime_shutdown_without_panicking() {
    if run_isolated_shutdown_test(TOKIO_SHUTDOWN_CHILD, TOKIO_SHUTDOWN_TEST) {
        return;
    }

    let future = {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("retained runtime should build");
        let timer = TokioTimer::from_handle(runtime.handle().clone());
        timer
            .after(Duration::from_secs(1))
            .expect("future deadline should register")
    };
    let polling = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("polling runtime should build");

    let error = polling
        .block_on(future)
        .expect_err("shutdown target runtime should fail the timer future");

    assert!(matches!(
        error,
        TimeError::TimerUnavailable {
            source: TimerUnavailableError::RuntimeShuttingDown,
        },
    ));
}

/// Verifies first registration after retained-runtime shutdown remains typed
/// and does not invoke the process panic hook.
#[test]
fn test_tokio_timer_registers_after_retained_runtime_shutdown_without_panicking() {
    if run_isolated_shutdown_test(
        TOKIO_POST_SHUTDOWN_REGISTRATION_CHILD,
        TOKIO_POST_SHUTDOWN_REGISTRATION_TEST,
    ) {
        return;
    }

    let timer = {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("retained runtime should build");
        TokioTimer::from_handle(runtime.handle().clone())
    };
    let future = timer
        .after(Duration::from_secs(1))
        .expect("shutdown runtime should still create a diagnostic future");
    let polling = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("polling runtime should build");

    let error = polling
        .block_on(future)
        .expect_err("shutdown target runtime should fail the timer future");

    assert!(matches!(
        error,
        TimeError::TimerUnavailable {
            source: TimerUnavailableError::RuntimeShuttingDown,
        },
    ));
}

/// Verifies that domain validation does not depend on an ambient runtime.
#[test]
fn test_tokio_timer_reports_foreign_deadline_outside_runtime() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("runtime should build");
    let timer = TokioTimer::from_handle(runtime.handle().clone());
    let foreign = ManualMonotonicClock::new().now();

    assert!(matches!(timer.at(foreign), Err(TimeError::ClockDomainMismatch { .. }),));
}
