// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::sync::Arc;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;
use std::time::Duration;

use qubit_atomic::atomic::primitive::AtomicUsize;
use qubit_clock::ManualMonotonicClock;
use qubit_clock::MonotonicClock;
use qubit_clock::MonotonicInstant;
use qubit_clock::StdMonotonicClock;
use qubit_clock::StdTimer;
use qubit_clock::TimeError;
use qubit_clock::Timer;

use super::internal::DestructorPanickingWaker;
use super::internal::PanickingWaker;
use super::support::block_on_timer_future;

#[test]
fn test_std_timer_new_registers_deadline() {
    let timer = StdTimer::new();
    let future = timer
        .after(Duration::from_millis(1))
        .expect("new timer should register a deadline");

    block_on_timer_future(future);
}

#[test]
fn test_std_timer_default_registers_deadline() {
    let timer = StdTimer::default();
    let future = timer
        .after(Duration::from_millis(1))
        .expect("default timer should register a deadline");

    block_on_timer_future(future);
}

#[test]
fn test_std_timer_returns_ready_future_for_reached_deadline() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
    let deadline = clock.now();
    let future = timer
        .at(deadline)
        .expect("reached deadline should register successfully");

    let mut future = future;
    assert!(matches!(
        future.as_mut().poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    ));
}

#[test]
fn test_std_timer_after_reports_duration_overflow() {
    let timer = StdTimer::new();

    assert!(matches!(timer.after(Duration::MAX), Err(TimeError::InstantOverflow)));
}

#[test]
fn test_std_timer_after_zero_returns_ready_future() {
    let timer = StdTimer::new();
    let mut future = timer.after(Duration::ZERO).expect("zero duration should register");

    assert!(matches!(
        future.as_mut().poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    ));
}

#[test]
fn test_std_timer_completes_real_short_deadline() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
    let future = timer
        .after(Duration::from_millis(5))
        .expect("short deadline should register");

    block_on_timer_future(future);
}

#[test]
fn test_std_timer_continues_after_registered_waker_panics() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
    let triggers = Arc::new(AtomicUsize::new(0));
    let mut panicking = timer
        .after(Duration::from_secs(1))
        .expect("panicking deadline should register");
    let waker = Waker::from(Arc::new(PanickingWaker(Arc::clone(&triggers))));
    let mut context = Context::from_waker(&waker);
    assert!(panicking.as_mut().poll(&mut context).is_pending());

    let survivor = timer
        .after(Duration::from_millis(1_100))
        .expect("surviving deadline should register");
    let (sender, receiver) = std::sync::mpsc::channel();
    let survivor_thread = std::thread::spawn(move || {
        block_on_timer_future(survivor);
        sender.send(()).expect("receiver should remain available");
    });

    assert_eq!(Ok(()), receiver.recv_timeout(Duration::from_secs(3)));
    survivor_thread.join().expect("survivor thread should join");
    assert!(
        triggers.load_seq_cst() >= 1,
        "registered panic waker should be triggered"
    );
}

#[test]
fn test_std_timer_survives_panicking_waker_payload_destructor() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
    let triggers = Arc::new(AtomicUsize::new(0));
    let mut panicking = timer
        .after(Duration::from_secs(1))
        .expect("panicking deadline should register");
    let waker = Waker::from(Arc::new(DestructorPanickingWaker(Arc::clone(&triggers))));
    let mut context = Context::from_waker(&waker);
    assert!(panicking.as_mut().poll(&mut context).is_pending());

    let survivor = timer
        .after(Duration::from_millis(1_100))
        .expect("surviving deadline should register");
    let (sender, receiver) = std::sync::mpsc::channel();
    let survivor_thread = std::thread::spawn(move || {
        block_on_timer_future(survivor);
        sender.send(()).expect("receiver should remain available");
    });

    assert_eq!(Ok(()), receiver.recv_timeout(Duration::from_secs(3)));
    survivor_thread.join().expect("survivor thread should join");
    assert!(
        triggers.load_seq_cst() >= 1,
        "registered panic waker should be triggered"
    );
}

#[test]
fn test_std_timer_rejects_foreign_deadline_immediately() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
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

/// Verifies that an unrepresentable native deadline reports exact overflow.
#[test]
fn test_std_timer_reports_native_instant_overflow() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
    let deadline = MonotonicInstant::new(clock.now().domain(), Duration::MAX);

    let error = match timer.at(deadline) {
        Ok(_) => panic!("overflowing native deadline should fail"),
        Err(error) => error,
    };

    assert!(matches!(error, TimeError::InstantOverflow));
}

#[test]
fn test_std_timer_retains_clock_domain_after_source_is_dropped() {
    let (timer, domain) = {
        let clock = StdMonotonicClock::new();
        let domain = clock.now().domain();
        (StdTimer::from_clock(&clock), domain)
    };

    assert_eq!(domain, timer.clock().now().domain());
    assert!(format!("{timer:?}").starts_with("StdTimer"));
}
