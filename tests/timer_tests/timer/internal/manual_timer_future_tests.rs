// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::sync::Arc;
use std::sync::atomic::AtomicUsize as StdAtomicUsize;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Poll;
use std::task::RawWaker;
use std::task::RawWakerVTable;
use std::task::Wake;
use std::task::Waker;
use std::time::Duration;

use qubit_atomic::atomic::primitive::AtomicUsize;
use qubit_clock::ManualMonotonicClock;
use qubit_clock::ManualTimer;
use qubit_clock::Timer;

#[derive(Default)]
struct WakeCounter(AtomicUsize);

impl Wake for WakeCounter {
    fn wake(self: Arc<Self>) {
        self.0.relaxed().fetch_inc();
    }
}

struct DropPanickingWake(Arc<StdAtomicUsize>);

// The fixture tests destructor panics; waking must not alter that behavior.
#[allow(clippy::manual_noop_waker)]
impl Wake for DropPanickingWake {
    fn wake(self: Arc<Self>) {}
}

impl Drop for DropPanickingWake {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
        panic!("intentional manual timer waker destructor panic");
    }
}

struct CloneDropState {
    drops: Arc<StdAtomicUsize>,
    panic_on_drop: bool,
}

impl Drop for CloneDropState {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
        assert!(!self.panic_on_drop, "intentional cloned waker destructor panic");
    }
}

unsafe fn clone_drop_raw_waker(data: *const ()) -> RawWaker {
    // SAFETY: Every vtable pointer is created from a live
    // `Box<CloneDropState>`.
    let state = unsafe { &*data.cast::<CloneDropState>() };
    let clone = Box::new(CloneDropState {
        drops: Arc::clone(&state.drops),
        panic_on_drop: true,
    });
    RawWaker::new(Box::into_raw(clone).cast(), &CLONE_DROP_WAKER_VTABLE)
}

unsafe fn consume_clone_drop_waker(data: *const ()) {
    // SAFETY: `clone_drop_waker` transfers this unique boxed pointer to a
    // RawWaker.
    drop(unsafe { Box::from_raw(data.cast_mut().cast::<CloneDropState>()) });
}

unsafe fn wake_clone_drop_waker(data: *const ()) {
    // SAFETY: A consuming wake owns the unique pointer supplied by its
    // RawWaker.
    unsafe { consume_clone_drop_waker(data) };
}

unsafe fn wake_clone_drop_waker_by_ref(_: *const ()) {}

static CLONE_DROP_WAKER_VTABLE: RawWakerVTable = RawWakerVTable::new(
    clone_drop_raw_waker,
    wake_clone_drop_waker,
    wake_clone_drop_waker_by_ref,
    consume_clone_drop_waker,
);

fn clone_drop_waker(drops: Arc<StdAtomicUsize>) -> Waker {
    let state = Box::new(CloneDropState {
        drops,
        panic_on_drop: false,
    });
    // SAFETY: The pointer and vtable agree on ownership and type.
    unsafe { Waker::from_raw(RawWaker::new(Box::into_raw(state).cast(), &CLONE_DROP_WAKER_VTABLE)) }
}

#[test]
fn test_manual_timer_future_registers_before_first_poll() {
    let clock = ManualMonotonicClock::new_shared();
    let timer = ManualTimer::from_clock(clock.as_ref());
    let future = timer
        .after(Duration::from_secs(4))
        .expect("manual timer registration should succeed");

    assert_eq!(1, clock.pending_waiters());
    assert_eq!(
        Some(Duration::from_secs(4)),
        clock.next_deadline().map(|value| value.elapsed_since_origin()),
    );
    drop(future);
    assert_eq!(0, clock.pending_waiters());
}

#[tokio::test]
async fn test_manual_timer_future_latches_completion_before_first_poll() {
    let clock = ManualMonotonicClock::new_shared();
    let timer = ManualTimer::from_clock(clock.as_ref());
    let future = timer
        .after(Duration::from_secs(2))
        .expect("manual timer registration should succeed");

    clock
        .advance(Duration::from_secs(2))
        .expect("manual time should advance");
    future.await.expect("manual timer should complete");
    assert_eq!(0, clock.pending_waiters());
}

#[test]
fn test_manual_timer_future_replaces_registered_waker() {
    let clock = ManualMonotonicClock::new_shared();
    let timer = ManualTimer::from_clock(clock.as_ref());
    let mut future = timer
        .after(Duration::from_secs(3))
        .expect("manual timer registration should succeed");
    let first_counter = Arc::new(WakeCounter::default());
    let second_counter = Arc::new(WakeCounter::default());
    let first_waker = Waker::from(Arc::clone(&first_counter));
    let second_waker = Waker::from(Arc::clone(&second_counter));
    let mut first_context = Context::from_waker(&first_waker);
    let mut second_context = Context::from_waker(&second_waker);
    assert!(future.as_mut().poll(&mut first_context).is_pending());
    assert!(future.as_mut().poll(&mut second_context).is_pending());

    clock
        .advance(Duration::from_secs(3))
        .expect("manual time should advance");

    assert_eq!(0, first_counter.0.load_relaxed());
    assert_eq!(1, second_counter.0.load_relaxed());
    assert!(matches!(future.as_mut().poll(&mut second_context), Poll::Ready(Ok(()))));
}

#[test]
fn test_manual_timer_future_remains_ready_after_waker_destructor_panics() {
    let clock = ManualMonotonicClock::new_shared();
    let timer = ManualTimer::from_clock(clock.as_ref());
    let mut future = timer
        .after(Duration::from_secs(3))
        .expect("manual timer registration should succeed");
    let drops = Arc::new(StdAtomicUsize::new(0));
    let waker = Waker::from(Arc::new(DropPanickingWake(Arc::clone(&drops))));
    {
        let mut context = Context::from_waker(&waker);
        assert!(future.as_mut().poll(&mut context).is_pending());
    }
    drop(waker);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        clock
            .advance(Duration::from_secs(3))
            .expect("manual time should advance");
    }));
    assert!(result.is_err(), "waker destructor should panic during notification");
    assert_eq!(1, drops.load(Ordering::SeqCst));
    assert!(matches!(
        future.as_mut().poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    ));
    drop(future);
    assert_eq!(1, drops.load(Ordering::SeqCst));
}

#[test]
fn test_manual_timer_future_latches_ready_before_candidate_destructor_panics() {
    let clock = ManualMonotonicClock::new_shared();
    let timer = ManualTimer::from_clock(clock.as_ref());
    let mut future = timer
        .after(Duration::from_secs(3))
        .expect("manual timer registration should succeed");
    clock
        .advance(Duration::from_secs(3))
        .expect("manual time should advance");
    let drops = Arc::new(StdAtomicUsize::new(0));
    let waker = clone_drop_waker(Arc::clone(&drops));
    let mut context = Context::from_waker(&waker);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| future.as_mut().poll(&mut context)));
    assert!(
        result.is_err(),
        "candidate destructor should panic after Ready is committed"
    );
    assert_eq!(1, drops.load(Ordering::SeqCst));
    assert!(matches!(
        future.as_mut().poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    ));
    drop(future);
    assert_eq!(1, drops.load(Ordering::SeqCst));
}
