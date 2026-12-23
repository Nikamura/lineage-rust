//! Counts the reads that were given up although the file is there: the server refuses it for now, or the network is gone.
//! What was built meanwhile lacks something. Whoever builds compares the count before and after, and builds again later.
//! A file that is missing or broken for good doesn't count, because no other try would bring it.

use std::cell::Cell;
use std::pin::pin;

/// What a build that lacks something says of itself.
pub const REFUSED: &str = "the server refuses some of the game files for now";

thread_local! {
    static COUNT: Cell<u32> = const { Cell::new(0) };
    static ALL: Cell<u32> = const { Cell::new(0) };
}

pub fn note() {
    COUNT.set(COUNT.get().wrapping_add(1));
    ALL.set(ALL.get().wrapping_add(1));
}

pub fn count() -> u32 {
    COUNT.get()
}

/// Counts those too that could be done without. If a build fails, it may be because of one of them.
pub fn count_all() -> u32 {
    ALL.get()
}

/// Does something that isn't part of a map and has a default for every file it can do without, such as the interface.
/// Reads that are given up meanwhile don't show in `count`.
pub fn spared<T>(work: impl FnOnce() -> T) -> T {
    let before = COUNT.get();
    let result = work();
    COUNT.set(before);
    result
}

/// The same for work in slices. What others do between the slices counts.
pub async fn spared_in_slices<T>(work: impl Future<Output = T>) -> T {
    let mut work = pin!(work);
    std::future::poll_fn(|context| spared(|| work.as_mut().poll(context))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slices;

    #[test]
    fn what_can_be_done_without_does_not_count() {
        let (counted, all) = (count(), count_all());
        slices::finish(async {
            spared_in_slices(async {
                note();
                slices::pause().await;
                note();
            }).await;
            spared(note);
        });
        assert_eq!((count(), count_all()), (counted, all + 3));
        note();
        assert_eq!((count(), count_all()), (counted + 1, all + 4));
    }
}
