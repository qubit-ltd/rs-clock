// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::collections::HashSet;
use std::time::Duration;

use qubit_clock::ClockDomain;
use qubit_clock::ManualMonotonicClock;
use qubit_clock::MonotonicClock;
use qubit_clock::MonotonicInstant;

#[test]
fn test_clock_domain_new_creates_distinct_domains() {
    let first = ClockDomain::new();
    let second = ClockDomain::new();

    assert_ne!(first, second);
    assert_ne!("0", first.to_string());
    assert_ne!("0", second.to_string());
}

#[test]
fn test_clock_domain_new_creates_distinct_domains_concurrently() {
    let workers: Vec<_> = (0..4)
        .map(|_| std::thread::spawn(|| (0..64).map(|_| ClockDomain::new()).collect::<Vec<_>>()))
        .collect();

    let domains: HashSet<_> = workers
        .into_iter()
        .flat_map(|worker| worker.join().expect("clock domain allocator should finish"))
        .collect();
    assert_eq!(256, domains.len());
}

#[test]
fn test_clock_domain_supports_hash_collections() {
    let first = ClockDomain::new();
    let second = ClockDomain::new();
    let domains = HashSet::from([first, second]);

    assert_eq!(2, domains.len());
}

#[test]
fn test_monotonic_instant_new_preserves_clock_domain() {
    let domain = ClockDomain::new();
    let instant = MonotonicInstant::new(domain, Duration::from_secs(3));

    assert_eq!(domain, instant.domain());
    assert_eq!(Duration::from_secs(3), instant.elapsed_since_origin());
}

#[test]
fn test_manual_monotonic_clock_creates_distinct_domains() {
    let first = ManualMonotonicClock::new().now().domain();
    let second = ManualMonotonicClock::new().now().domain();

    assert_ne!(first, second);
}
