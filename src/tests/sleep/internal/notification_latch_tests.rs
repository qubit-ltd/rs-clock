// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use loom::model;
use loom::sync::Arc;
use loom::sync::atomic::AtomicUsize;
use loom::sync::atomic::Ordering;
use loom::thread;

use crate::sleep::internal::notification_latch::NotificationLatch;

/// Verifies a notification racing with a take is observed exactly once.
#[test]
fn test_loom_notification_latch_preserves_notify_racing_with_take() {
    model(|| {
        let latch = Arc::new(NotificationLatch::new());
        let take_latch = Arc::clone(&latch);
        let notify_latch = Arc::clone(&latch);
        let taker = thread::spawn(move || take_latch.take_notification());
        let notifier = thread::spawn(move || notify_latch.notify());

        let observed_while_racing = taker.join().expect("taker should finish");
        notifier.join().expect("notifier should finish");
        let observed_after_join = latch.take_notification();

        assert_ne!(
            observed_while_racing, observed_after_join,
            "the racing notification must be observed exactly once: racing={observed_while_racing}, after_join={observed_after_join}",
        );
    });
}

/// Verifies concurrent notifications coalesce into one latched observation.
#[test]
fn test_loom_notification_latch_coalesces_concurrent_notifications() {
    model(|| {
        let latch = Arc::new(NotificationLatch::new());
        let first_latch = Arc::clone(&latch);
        let second_latch = Arc::clone(&latch);
        let first = thread::spawn(move || first_latch.notify());
        let second = thread::spawn(move || second_latch.notify());

        first.join().expect("first notifier should finish");
        second.join().expect("second notifier should finish");

        assert!(latch.take_notification());
        assert!(!latch.take_notification());
        latch.notify();
        latch.clear_notification();
        assert!(!latch.take_notification());
    });
}

/// Verifies that taking a notification publishes preceding independent data.
#[test]
fn test_loom_notification_latch_publishes_independent_data() {
    model(|| {
        let latch = Arc::new(NotificationLatch::new());
        let published = Arc::new(AtomicUsize::new(0));
        let producer_latch = Arc::clone(&latch);
        let producer_data = Arc::clone(&published);
        let producer = thread::spawn(move || {
            producer_data.store(42, Ordering::Relaxed);
            producer_latch.notify();
        });
        let consumer_latch = Arc::clone(&latch);
        let consumer_data = Arc::clone(&published);
        let consumer = thread::spawn(move || {
            while !consumer_latch.take_notification() {
                thread::yield_now();
            }
            assert_eq!(42, consumer_data.load(Ordering::Relaxed));
        });

        consumer.join().expect("consumer should observe publication");
        producer.join().expect("producer should finish");
    });
}
