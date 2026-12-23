//! Long work done a little at a time, by a browser that computes and draws on the same thread.
//!
//! The work is an `async` function that calls `breathe` between two steps. Whoever has a frame to spare goes on with it
//! through `advance`. Everybody else uses `finish`, which does it all at once, as if the steps weren't there.

use std::cell::Cell;
use std::future::Future;
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};
use web_time::{Duration, Instant};

pub type Work<T> = Pin<Box<dyn Future<Output = T>>>;

thread_local! {
    /// When the current slice ends. `None` outside of one.
    static END: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn poll<T>(work: Pin<&mut (impl Future<Output = T> + ?Sized)>, end: Option<Instant>) -> Poll<T> {
    let outer = END.replace(end);
    let result = work.poll(&mut Context::from_waker(Waker::noop()));
    END.set(outer);
    result
}

/// Goes on with the work for about as long as `time`: until the first `breathe` after that.
pub fn advance<T>(work: Pin<&mut (impl Future<Output = T> + ?Sized)>, time: Duration) -> Poll<T> {
    poll(work, Some(Instant::now() + time))
}

/// Goes on without looking at the time, until the work is done or waits for more than time and files.
pub fn go_on<T>(work: Pin<&mut (impl Future<Output = T> + ?Sized)>) -> Poll<T> {
    poll(work, None)
}

/// Does all of the work now.
pub fn finish<T>(work: impl Future<Output = T>) -> T {
    match poll(pin!(work), None) {
        Poll::Ready(result) => result,
        Poll::Pending => unreachable!("only a slice ends early"),
    }
}

/// Whether the work is being done in slices. If not, it has to wait for what it reads.
pub fn active() -> bool {
    END.get().is_some()
}

/// Ends the slice if its time is up.
pub async fn breathe() {
    if END.get().is_some_and(|end| Instant::now() >= end) {
        pause().await;
    }
}

/// Ends the slice, for work that can't go on yet. Outside of a slice it does nothing.
pub async fn pause() {
    let mut paused = !active();
    std::future::poll_fn(|_| if std::mem::replace(&mut paused, true) { Poll::Ready(()) } else { Poll::Pending }).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn count(to: u32) -> u32 {
        for _ in 0..to {
            breathe().await;
        }
        to
    }

    #[test]
    fn each_slice_makes_progress_even_without_time() {
        let mut work = pin!(count(3));
        for _ in 0..3 {
            assert_eq!(advance(work.as_mut(), Duration::ZERO), Poll::Pending);
        }
        assert_eq!(advance(work, Duration::ZERO), Poll::Ready(3));
    }

    #[test]
    fn a_slice_with_time_left_goes_on() {
        assert_eq!(advance(pin!(count(1000)), Duration::from_secs(3600)), Poll::Ready(1000));
    }

    #[test]
    fn finishing_never_stops_also_inside_a_slice() {
        async fn nested() -> (u32, bool) {
            (finish(count(5)), active())
        }
        assert_eq!(finish(count(5)), 5);
        assert_eq!(advance(pin!(nested()), Duration::ZERO), Poll::Ready((5, true)));
        assert!(!active());
    }
}
