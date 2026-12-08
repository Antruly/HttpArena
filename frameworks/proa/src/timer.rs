//! A per-worker timer for `/delay/{ms}`, accurate to microseconds.
//!
//! tokio's timer wheel ticks in whole milliseconds and rounds every deadline up
//! to the next tick, and an idle worker sleeps in `epoll_wait`, whose timeout is
//! also whole milliseconds. Against a 10 ms wait that adds one to three
//! milliseconds to every request. Here each worker keeps its own queue of
//! deadlines and a `timerfd` armed for the earliest one, registered in the
//! worker's own event loop. Expired entries are also swept whenever a new delay
//! starts. Nothing is released before its deadline: an entry fires only once
//! `Instant::now()` has reached it.

use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::BinaryHeap,
    future::Future,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    pin::Pin,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use tokio::io::{Interest, unix::AsyncFd};

/// The soonest the timerfd is re-armed after it last fired. Releasing expiries
/// at most every quarter millisecond keeps the responses they trigger batched:
/// CPU per request stays within about 10% of tokio's wheel on Zen 2, while the
/// average overshoot is about a tenth of a millisecond instead of one to three.
/// (A 100 us cadence gave no more throughput for 4% more CPU per request; a
/// backstop-only timer that relied on the sweep was no better than tokio's,
/// because the requests that would sweep wait on the responses it holds back.)
const MIN_REARM: Duration = Duration::from_micros(250);

struct Entry {
    deadline: Instant,
    waker: Waker,
}

impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline
    }
}

impl Eq for Entry {}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Entry {
    // Reversed: BinaryHeap is a max-heap and the earliest deadline must be on top.
    fn cmp(&self, other: &Self) -> Ordering {
        other.deadline.cmp(&self.deadline)
    }
}

struct Queue {
    heap: BinaryHeap<Entry>,
    fd: Option<libc::c_int>,
    armed: Option<Instant>,
}

impl Queue {
    const fn new() -> Self {
        Self {
            heap: BinaryHeap::new(),
            fd: None,
            armed: None,
        }
    }

    fn fire_due(&mut self, now: Instant) {
        while let Some(top) = self.heap.peek() {
            if top.deadline > now {
                break;
            }
            if let Some(entry) = self.heap.pop() {
                entry.waker.wake();
            }
        }
    }

    fn arm(&mut self, now: Instant) {
        let (Some(fd), Some(top)) = (self.fd, self.heap.peek()) else {
            return;
        };
        let target = top.deadline.max(now + MIN_REARM);
        if self.armed.is_some_and(|armed| armed <= target) {
            return;
        }
        let wait = target - now;
        let spec = libc::itimerspec {
            it_interval: libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: libc::timespec {
                tv_sec: wait.as_secs() as libc::time_t,
                tv_nsec: wait.subsec_nanos() as libc::c_long,
            },
        };
        // SAFETY: `fd` is this worker's timerfd and `spec` is a valid itimerspec.
        unsafe { libc::timerfd_settime(fd, 0, &spec, std::ptr::null_mut()) };
        self.armed = Some(target);
    }
}

thread_local! {
    static QUEUE: RefCell<Queue> = const { RefCell::new(Queue::new()) };
}

/// Starts this worker's timer. Must run inside the worker's runtime, before any
/// delay is polled on it.
pub fn start() -> io::Result<()> {
    // SAFETY: plain syscall; the result is checked before use.
    let raw = unsafe {
        libc::timerfd_create(
            libc::CLOCK_MONOTONIC,
            libc::TFD_NONBLOCK | libc::TFD_CLOEXEC,
        )
    };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a fresh descriptor owned by nothing else, and the OwnedFd
    // keeps it open for as long as the AsyncFd that owns it.
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    // SAFETY: as above; `as_raw_fd` on an OwnedFd always returns the same fd.
    let fd = unsafe { AsyncFd::register_with_interest(owned, Interest::READABLE) }
        .map_err(io::Error::from)?;
    QUEUE.with_borrow_mut(|q| q.fd = Some(raw));
    tokio::spawn(async move {
        loop {
            let Ok(mut guard) = fd.readable().await else {
                return;
            };
            let mut expirations = [0u8; 8];
            // SAFETY: reads the 8-byte expiration counter into a local buffer.
            unsafe { libc::read(fd.as_raw_fd(), expirations.as_mut_ptr().cast(), 8) };
            guard.clear_ready();
            QUEUE.with_borrow_mut(|q| {
                let now = Instant::now();
                q.armed = None;
                q.fire_due(now);
                q.arm(now);
            });
        }
    });
    Ok(())
}

/// Waits until `duration` has elapsed.
pub fn delay(duration: Duration) -> Delay {
    let now = Instant::now();
    // A delay too long to represent is, for any client, one that never ends.
    let deadline = now
        .checked_add(duration)
        .unwrap_or_else(|| now + Duration::from_secs(100 * 365 * 24 * 3600));
    Delay {
        deadline,
        queued: false,
    }
}

pub struct Delay {
    deadline: Instant,
    queued: bool,
}

impl Future for Delay {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        let now = Instant::now();
        if now >= this.deadline {
            return Poll::Ready(());
        }
        QUEUE.with_borrow_mut(|q| {
            q.fire_due(now);
            if !this.queued {
                q.heap.push(Entry {
                    deadline: this.deadline,
                    waker: cx.waker().clone(),
                });
                q.arm(now);
            }
        });
        this.queued = true;
        Poll::Pending
    }
}
