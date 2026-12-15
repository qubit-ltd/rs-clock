// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::io;
use std::time::Duration;

use qubit_clock::ClockDomain;
use qubit_clock::ManualMonotonicClock;
use qubit_clock::MonotonicClock;
use qubit_clock::TimeError;
use qubit_clock::TimerUnavailableError;

#[test]
fn test_time_error_clock_domain_mismatch_display() {
    let error = TimeError::ClockDomainMismatch {
        expected: ClockDomain::new(),
        actual: ClockDomain::new(),
    };
    assert!(
        error
            .to_string()
            .starts_with("monotonic clock domain mismatch: expected "),
        "domain mismatch error should include the expected domain",
    );
}

#[test]
fn test_time_error_other_variants_display() {
    assert_eq!("monotonic instant overflow", TimeError::InstantOverflow.to_string(),);
    assert_eq!(
        "manual monotonic time cannot move backward from 10s to 5s",
        TimeError::CannotMoveBackward {
            current_elapsed: Duration::from_secs(10),
            requested_elapsed: Duration::from_secs(5),
        }
        .to_string(),
    );
    let error = invalid_instant_order_error();
    assert_eq!(
        "instant at 1s cannot be earlier than supplied instant at 2s",
        error.to_string(),
    );
    let TimeError::InvalidInstantOrder {
        current_elapsed,
        earlier_elapsed,
    } = error
    else {
        panic!("reverse duration_since should report InvalidInstantOrder");
    };
    assert_eq!(Duration::from_secs(1), current_elapsed);
    assert_eq!(Duration::from_secs(2), earlier_elapsed);
    assert_eq!(
        "monotonic timer is unavailable: timer backend 'test' is unavailable: \
         offline",
        TimeError::TimerUnavailable {
            source: TimerUnavailableError::BackendUnavailable {
                backend: "test",
                source: Box::new(io::Error::other("offline")),
            },
        }
        .to_string(),
    );
}

fn invalid_instant_order_error() -> TimeError {
    let clock = ManualMonotonicClock::new();
    let origin = clock.now();
    let current = origin.checked_add(Duration::from_secs(1)).expect("instant should fit");
    let earlier = origin.checked_add(Duration::from_secs(2)).expect("instant should fit");
    current.duration_since(earlier).expect_err("reverse order is invalid")
}

#[test]
fn test_time_error_implements_std_error() {
    fn assert_error<T: std::error::Error>() {}
    assert_error::<TimeError>();
}

#[test]
fn test_timer_unavailable_error_converts_to_time_error() {
    let error: TimeError = TimerUnavailableError::SchedulerWorkerTerminated.into();

    assert!(matches!(
        error,
        TimeError::TimerUnavailable {
            source: TimerUnavailableError::SchedulerWorkerTerminated,
        }
    ));
}
