// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::sync::Arc;
use std::sync::Barrier;
use std::sync::mpsc::sync_channel;
use std::thread;
use std::time::Duration;

use qubit_clock::MonotonicClock;
use qubit_clock::StdMonotonicClock;
use qubit_clock::StdTimer;
use qubit_clock::Timer;

use super::super::support::block_on_timer_future;

/// Delay retained by the scheduler before the earlier registration arrives.
const LATER_DEADLINE_DELAY: Duration = Duration::from_secs(30);

/// Delay used by the registration that must interrupt the worker wait.
const EARLIER_DEADLINE_DELAY: Duration = Duration::from_millis(10);

/// Generous real-time guard that detects a worker left on the later deadline.
const EARLIER_COMPLETION_GUARD: Duration = Duration::from_secs(5);

/// Verifies that a newly registered earlier deadline interrupts the worker's
/// existing wait for a much later deadline.
#[test]
fn test_std_timer_scheduler_state_wakes_for_new_earlier_deadline() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
    let later = timer
        .after(LATER_DEADLINE_DELAY)
        .expect("later deadline should register");
    let earlier = timer
        .after(EARLIER_DEADLINE_DELAY)
        .expect("earlier deadline should register");
    let (completion_sender, completion_receiver) = sync_channel(1);
    let waiter = thread::spawn(move || {
        block_on_timer_future(earlier);
        let _ = completion_sender.send(());
    });

    let completion = completion_receiver.recv_timeout(EARLIER_COMPLETION_GUARD);
    drop(later);

    completion.expect("earlier deadline should complete before liveness guard");
    waiter.join().expect("earlier deadline waiter should finish");
}

/// Verifies that the shared scheduler completes a batch of equal deadlines.
#[test]
fn test_std_timer_scheduler_state_completes_many_deadlines() {
    let clock = StdMonotonicClock::new();
    let timer = StdTimer::from_clock(&clock);
    let deadline = clock
        .now()
        .checked_add(Duration::from_millis(250))
        .expect("shared deadline should be representable");
    let futures = (0..32)
        .map(|_| timer.at(deadline))
        .collect::<Result<Vec<_>, _>>()
        .expect("all deadlines should register");

    let (completion_sender, completion_receiver) = sync_channel(32);
    let start = Arc::new(Barrier::new(futures.len() + 1));
    let waiters = futures
        .into_iter()
        .map(|future| {
            let completion_sender = completion_sender.clone();
            let start = Arc::clone(&start);
            thread::spawn(move || {
                start.wait();
                block_on_timer_future(future);
                let _ = completion_sender.send(());
            })
        })
        .collect::<Vec<_>>();
    drop(completion_sender);
    let completion_deadline = std::time::Instant::now()
        .checked_add(EARLIER_COMPLETION_GUARD)
        .expect("completion guard should be representable");
    start.wait();
    for _ in 0..waiters.len() {
        let remaining = completion_deadline.saturating_duration_since(std::time::Instant::now());
        completion_receiver
            .recv_timeout(remaining)
            .expect("every equal-deadline waiter should complete within the guard");
    }
    waiters
        .into_iter()
        .for_each(|waiter| waiter.join().expect("timer waiter should finish"));
}
