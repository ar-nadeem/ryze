//! A bounded queue with a deadline, standing in for Go's channels.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// A lock whose data stays valid even if a holder panicked.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits on `cond` until notified or `deadline`. True when the deadline passed
/// before the wait.
pub(crate) fn wait<'a, T>(
    cond: &Condvar,
    guard: MutexGuard<'a, T>,
    deadline: Option<Instant>,
) -> (MutexGuard<'a, T>, bool) {
    let Some(deadline) = deadline else {
        return (
            cond.wait(guard).unwrap_or_else(PoisonError::into_inner),
            false,
        );
    };
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return (guard, true);
    }
    let (guard, _) = cond
        .wait_timeout(guard, left)
        .unwrap_or_else(PoisonError::into_inner);
    (guard, false)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PopError {
    Timeout,
    Closed,
}

struct State<T> {
    items: VecDeque<T>,
    closed: bool,
}

pub(crate) struct Queue<T> {
    state: Mutex<State<T>>,
    cond: Condvar,
    cap: usize,
}

impl<T> Queue<T> {
    pub fn new(cap: usize) -> Self {
        Queue {
            state: Mutex::new(State {
                items: VecDeque::new(),
                closed: false,
            }),
            cond: Condvar::new(),
            cap,
        }
    }

    /// Adds an item. A full queue drops its oldest one, so a slow reader never
    /// blocks the network thread.
    pub fn push(&self, item: T) {
        let mut s = lock(&self.state);
        if s.closed {
            return;
        }
        if s.items.len() >= self.cap {
            s.items.pop_front();
        }
        s.items.push_back(item);
        drop(s);
        self.cond.notify_one();
    }

    /// Takes the oldest item. Items queued before `close` are still returned.
    pub fn pop(&self, deadline: Option<Instant>) -> Result<T, PopError> {
        let mut s = lock(&self.state);
        loop {
            if let Some(item) = s.items.pop_front() {
                return Ok(item);
            }
            if s.closed {
                return Err(PopError::Closed);
            }
            let expired;
            (s, expired) = wait(&self.cond, s, deadline);
            if expired {
                return Err(PopError::Timeout);
            }
        }
    }

    pub fn clear(&self) {
        lock(&self.state).items.clear();
    }

    pub fn close(&self) {
        lock(&self.state).closed = true;
        self.cond.notify_all();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        lock(&self.state).items.len()
    }
}

/// Admits one holder at a time and lets waiters give up at a deadline. Replies
/// are matched by content only, so two callers waiting at once would take and
/// drop each other's.
pub(crate) struct Turn {
    busy: Mutex<(bool, bool)>, // (held, closed)
    cond: Condvar,
}

pub(crate) struct TurnGuard<'a>(&'a Turn);

impl Turn {
    pub fn new() -> Self {
        Turn {
            busy: Mutex::new((false, false)),
            cond: Condvar::new(),
        }
    }

    pub fn take(&self, deadline: Option<Instant>) -> Result<TurnGuard<'_>, PopError> {
        let mut s = lock(&self.busy);
        loop {
            if s.1 {
                return Err(PopError::Closed);
            }
            if !s.0 {
                s.0 = true;
                return Ok(TurnGuard(self));
            }
            let expired;
            (s, expired) = wait(&self.cond, s, deadline);
            if expired {
                return Err(PopError::Timeout);
            }
        }
    }

    pub fn close(&self) {
        lock(&self.busy).1 = true;
        self.cond.notify_all();
    }
}

impl Drop for TurnGuard<'_> {
    fn drop(&mut self) {
        lock(&self.0.busy).0 = false;
        self.0.cond.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn full_queue_drops_oldest() {
        let q = Queue::new(3);
        (0..5).for_each(|i| q.push(i));
        assert_eq!(q.len(), 3);
        assert_eq!(q.pop(None), Ok(2));
    }

    #[test]
    fn pop_times_out_then_sees_close_after_drain() {
        let q = Queue::new(3);
        let soon = Instant::now() + Duration::from_millis(20);
        assert_eq!(q.pop(Some(soon)), Err(PopError::Timeout));
        q.push(1);
        q.close();
        q.push(2);
        assert_eq!(q.pop(None), Ok(1));
        assert_eq!(q.pop(None), Err(PopError::Closed));
    }

    #[test]
    fn turn_waits_for_holder_and_close() {
        let t = Turn::new();
        let held = t.take(None).ok().unwrap();
        let soon = Some(Instant::now() + Duration::from_millis(20));
        assert_eq!(t.take(soon).err(), Some(PopError::Timeout));
        std::thread::scope(|s| {
            let waiter = s.spawn(|| t.take(None).err());
            std::thread::sleep(Duration::from_millis(20));
            t.close();
            assert_eq!(waiter.join().unwrap(), Some(PopError::Closed));
        });
        drop(held);
    }
}
