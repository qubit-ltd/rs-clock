// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::mpsc::SyncSender;
use std::sync::mpsc::sync_channel;
use std::task::Context;
use std::task::Poll;
use std::task::RawWaker;
use std::task::RawWakerVTable;
use std::task::Wake;
use std::task::Waker;
use std::thread;
use std::time::Duration;

use qubit_atomic::atomic::primitive::AtomicUsize;
use qubit_clock::ManualMonotonicClock;
use qubit_clock::MonotonicClock;
use qubit_clock::Timer;

struct DeadlineCloneState {
    drops: Arc<AtomicUsize>,
    panic_on_drop: bool,
}

impl Drop for DeadlineCloneState {
    fn drop(&mut self) {
        self.drops.seq_cst().fetch_inc();
        assert!(!self.panic_on_drop, "intentional deadline waker destructor panic");
    }
}

unsafe fn clone_deadline_waker(data: *const ()) -> RawWaker {
    // SAFETY: The vtable receives a live boxed `DeadlineCloneState` pointer.
    let state = unsafe { &*data.cast::<DeadlineCloneState>() };
    let clone = Box::new(DeadlineCloneState {
        drops: Arc::clone(&state.drops),
        panic_on_drop: true,
    });
    RawWaker::new(Box::into_raw(clone).cast(), &DEADLINE_WAKER_VTABLE)
}

unsafe fn drop_deadline_waker(data: *const ()) {
    // SAFETY: This vtable operation consumes the unique pointer from a
    // RawWaker.
    drop(unsafe { Box::from_raw(data.cast_mut().cast::<DeadlineCloneState>()) });
}

unsafe fn wake_deadline_waker(data: *const ()) {
    // SAFETY: Consuming wake owns the unique pointer from a RawWaker.
    unsafe { drop_deadline_waker(data) };
}

unsafe fn wake_deadline_waker_by_ref(_: *const ()) {}

static DEADLINE_WAKER_VTABLE: RawWakerVTable = RawWakerVTable::new(
    clone_deadline_waker,
    wake_deadline_waker,
    wake_deadline_waker_by_ref,
    drop_deadline_waker,
);

fn deadline_waker(drops: Arc<AtomicUsize>) -> Waker {
    let state = Box::new(DeadlineCloneState {
        drops,
        panic_on_drop: false,
    });
    // SAFETY: The boxed state and vtable use matching ownership operations.
    unsafe { Waker::from_raw(RawWaker::new(Box::into_raw(state).cast(), &DEADLINE_WAKER_VTABLE)) }
}

#[derive(Default)]
struct WakeCounter {
    wakes: AtomicUsize,
}

impl Wake for WakeCounter {
    fn wake(self: Arc<Self>) {
        self.wakes.seq_cst().fetch_inc();
    }
}

/// Re-enters its manual clock when the final observer waker is dropped.
struct ReentrantDropWaker {
    /// Clock whose state lock must already have been released.
    clock: Weak<ManualMonotonicClock>,
    /// Signals that the re-entrant destructor completed.
    drop_completed: SyncSender<()>,
}

impl Wake for ReentrantDropWaker {
    /// Ignores wake requests because this test exercises only destruction.
    fn wake(self: Arc<Self>) {
        drop(self);
    }
}

impl Drop for ReentrantDropWaker {
    /// Reads the clock during destruction and then signals completion.
    fn drop(&mut self) {
        if let Some(clock) = self.clock.upgrade() {
            let _ = clock.pending_waiters();
        }
        let _ = self.drop_completed.send(());
    }
}

#[test]
fn test_manual_deadline_future_returns_earliest_existing_deadline() {
    let clock = Arc::new(ManualMonotonicClock::new());
    let timer = clock.new_timer();
    let _later = timer
        .after(Duration::from_secs(5))
        .expect("later deadline should register");
    let _earlier = timer
        .after(Duration::from_secs(2))
        .expect("earlier deadline should register");
    let mut observer = pin!(clock.wait_for_next_deadline_async());
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);

    let Poll::Ready(deadline) = observer.as_mut().poll(&mut context) else {
        panic!("existing future deadline should be ready");
    };
    assert_eq!(Duration::from_secs(2), deadline.elapsed_since_origin());
}

#[test]
fn test_manual_deadline_future_ignores_cancelled_deadline_before_poll() {
    let clock = ManualMonotonicClock::new_shared();
    let timer = clock.new_timer();
    let mut observer = pin!(clock.wait_for_next_deadline_async());
    let cancelled = timer
        .after(Duration::from_secs(3))
        .expect("cancelled deadline should register");
    drop(cancelled);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);

    assert_eq!(Poll::Pending, observer.as_mut().poll(&mut context));

    let _active = timer
        .after(Duration::from_secs(2))
        .expect("active deadline should register");
    let Poll::Ready(deadline) = observer.as_mut().poll(&mut context) else {
        panic!("the active future deadline should be ready");
    };
    assert_eq!(Duration::from_secs(2), deadline.elapsed_since_origin());
}

#[test]
fn test_manual_deadline_future_ignores_already_due_waiters() {
    let clock = Arc::new(ManualMonotonicClock::new());
    let timer = clock.new_timer();
    let due = timer
        .after(Duration::from_secs(1))
        .expect("due deadline should register");
    clock
        .advance(Duration::from_secs(1))
        .expect("short manual advance should succeed");
    let mut observer = pin!(clock.wait_for_next_deadline_async());
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    assert_eq!(Poll::Pending, observer.as_mut().poll(&mut context));

    let _future = timer
        .after(Duration::from_secs(2))
        .expect("future deadline should register");

    let Poll::Ready(deadline) = observer.as_mut().poll(&mut context) else {
        panic!("new future deadline should be ready");
    };
    assert_eq!(Duration::from_secs(3), deadline.elapsed_since_origin());
    drop(due);
}

#[test]
fn test_manual_deadline_future_wakes_when_deadline_registers() {
    let clock = Arc::new(ManualMonotonicClock::new());
    let timer = clock.new_timer();
    let mut observer = pin!(clock.wait_for_next_deadline_async());
    let wake_counter = Arc::new(WakeCounter::default());
    let waker = Waker::from(Arc::clone(&wake_counter));
    let mut context = Context::from_waker(&waker);
    assert_eq!(Poll::Pending, observer.as_mut().poll(&mut context));

    let _future = timer
        .after(Duration::from_secs(2))
        .expect("wake-triggering deadline should register");

    assert_eq!(1, wake_counter.wakes.load_seq_cst());
    assert!(observer.as_mut().poll(&mut context).is_ready());
}

#[test]
fn test_manual_deadline_future_reuses_registered_waker() {
    let clock = Arc::new(ManualMonotonicClock::new());
    let wake_counter = Arc::new(WakeCounter::default());
    let waker = Waker::from(Arc::clone(&wake_counter));
    let mut context = Context::from_waker(&waker);
    let mut observer = pin!(clock.wait_for_next_deadline_async());

    assert_eq!(Poll::Pending, observer.as_mut().poll(&mut context));
    assert_eq!(Poll::Pending, observer.as_mut().poll(&mut context));
    assert_eq!(0, wake_counter.wakes.load_seq_cst());
}

#[test]
fn test_manual_deadline_future_replacement_drops_waker_outside_clock_lock() {
    let clock = Arc::new(ManualMonotonicClock::new());
    let mut observer = Box::pin(clock.wait_for_next_deadline_async());
    let (drop_completed, drop_observer) = sync_channel(1);
    {
        let waker = Waker::from(Arc::new(ReentrantDropWaker {
            clock: Arc::downgrade(&clock),
            drop_completed,
        }));
        let mut context = Context::from_waker(&waker);
        assert_eq!(Poll::Pending, observer.as_mut().poll(&mut context));
    }

    let replacement = thread::spawn(move || {
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);
        assert_eq!(Poll::Pending, observer.as_mut().poll(&mut context));
        observer
    });
    drop_observer
        .recv_timeout(Duration::from_secs(1))
        .expect("replaced observer waker should re-enter the unlocked clock");
    let observer = replacement.join().expect("observer replacement poll should finish");
    drop(observer);
}

#[test]
fn test_manual_deadline_future_returns_earliest_deadline_at_poll() {
    let clock = ManualMonotonicClock::new_shared();
    let timer = clock.new_timer();
    let mut observer = pin!(clock.wait_for_next_deadline_async());
    let _later = timer
        .after(Duration::from_secs(4))
        .expect("later deadline should register");
    let _earlier = timer
        .after(Duration::from_secs(1))
        .expect("earlier deadline should register");
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);

    let Poll::Ready(deadline) = observer.as_mut().poll(&mut context) else {
        panic!("an active future deadline should be ready");
    };
    assert_eq!(Duration::from_secs(1), deadline.elapsed_since_origin());
}

#[test]
fn test_manual_deadline_future_unregisters_on_drop() {
    let clock = Arc::new(ManualMonotonicClock::new());
    let timer = clock.new_timer();
    let wake_counter = Arc::new(WakeCounter::default());
    let waker = Waker::from(Arc::clone(&wake_counter));
    let mut context = Context::from_waker(&waker);
    let mut observer = Box::pin(clock.wait_for_next_deadline_async());
    assert_eq!(Poll::Pending, observer.as_mut().poll(&mut context));
    drop(observer);

    let _future = timer
        .after(Duration::from_secs(2))
        .expect("post-drop deadline should register");

    assert_eq!(0, wake_counter.wakes.load_seq_cst());
}

#[test]
fn test_manual_deadline_future_retains_selected_deadline_after_waker_destructor_panics() {
    let clock = ManualMonotonicClock::new_shared();
    let timer = clock.new_timer();
    let mut observer = Box::pin(clock.wait_for_next_deadline_async());
    let _deadline = timer.after(Duration::from_secs(2)).expect("deadline should register");
    let drops = Arc::new(AtomicUsize::new(0));
    let waker = deadline_waker(Arc::clone(&drops));
    let mut context = Context::from_waker(&waker);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| observer.as_mut().poll(&mut context)));
    assert!(
        result.is_err(),
        "candidate destructor should panic after selection is committed"
    );
    assert_eq!(1, drops.load_seq_cst());
    let Poll::Ready(deadline) = observer.as_mut().poll(&mut Context::from_waker(Waker::noop())) else {
        panic!("selected deadline should remain ready after unwind");
    };
    assert_eq!(Duration::from_secs(2), deadline.elapsed_since_origin());
    drop(observer);
    assert_eq!(1, drops.load_seq_cst());
}
