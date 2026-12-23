use killer_platform::deferred_io::{self, Ticket};
use killer_platform::time::Instant;
use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::task::Poll;

/// What reading may take of each frame in a browser, which reads and draws on the same thread.
const BUDGET_MS: f64 = 4.0;

/// Things from the game files that are read once and never waited for. In a browser their files may first have to come
/// from the server, and until then they are `Pending`. They are read to the end even if nobody asks again, so that the
/// next one who does finds them ready. Everywhere else they are ready at once.
pub struct Background<K, T> {
    /// `None` for what the client doesn't have.
    read: HashMap<K, Option<T>>,
    reading: Vec<(K, Ticket)>,
    spent_ms: f64,
}

impl<K, T> Default for Background<K, T> {
    fn default() -> Self {
        Self { read: HashMap::new(), reading: Vec::new(), spent_ms: 0.0 }
    }
}

impl<K: Eq + Hash, T> Background<K, T> {
    /// `load` gives a ticket when it lacks a part of a file. It has to leave nothing behind then, because it runs again.
    pub fn get<Q>(&mut self, key: &Q, load: impl FnOnce(&Q) -> Result<Option<T>, Ticket>) -> Poll<Option<&T>>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ToOwned<Owned = K> + ?Sized,
    {
        if !self.read.contains_key(key) {
            if self.reading.iter().any(|(reading, _)| reading.borrow() == key) {
                return Poll::Pending;
            }
            match self.attempt(|| load(key)) {
                Ok(found) => {
                    self.read.insert(key.to_owned(), found);
                }
                Err(missing) => {
                    self.reading.push((key.to_owned(), missing));
                    deferred_io::dispatch();
                    return Poll::Pending;
                }
            }
        }
        Poll::Ready(self.read.get(key).and_then(Option::as_ref))
    }

    /// Goes on with what is being read. To be called once a frame.
    pub fn poll(&mut self, mut load: impl FnMut(&K) -> Result<Option<T>, Ticket>) {
        self.spent_ms = 0.0;
        for (key, ticket) in std::mem::take(&mut self.reading) {
            if !deferred_io::ready(&ticket) {
                self.reading.push((key, ticket));
                continue;
            }
            match self.attempt(|| load(&key)) {
                Ok(found) => {
                    self.read.insert(key, found);
                }
                Err(missing) => self.reading.push((key, missing)),
            }
        }
        deferred_io::dispatch();
    }

    fn attempt(&mut self, load: impl FnOnce() -> Result<Option<T>, Ticket>) -> Result<Option<T>, Ticket> {
        if cfg!(target_arch = "wasm32") && self.spent_ms >= BUDGET_MS {
            return Err(Ticket::default());
        }
        let started = Instant::now();
        let loaded = load();
        self.spent_ms += started.elapsed().as_secs_f64() * 1000.0;
        loaded
    }

    /// What has been read already.
    pub fn held<Q>(&self, key: &Q) -> Option<&T>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.read.get(key)?.as_ref()
    }

    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.read.values().flatten()
    }

    /// Drops what `keep` refuses. It is read again when somebody asks for it.
    pub fn retain(&mut self, mut keep: impl FnMut(&K, &T) -> bool) {
        self.read.retain(|key, found| found.as_ref().is_none_or(|found| keep(key, found)));
    }

    pub fn clear(&mut self) {
        self.read.clear();
        self.reading.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_lacks_a_file_is_pending_until_a_later_poll_reads_it() {
        let mut names = Background::<String, usize>::default();
        assert_eq!(names.get("fire", |_| Err(Ticket::default())), Poll::Pending);
        assert_eq!(names.get("fire", |_| panic!("asked for once")), Poll::Pending);
        names.poll(|name| {
            assert_eq!(name, "fire");
            Err(Ticket::default())
        });
        assert_eq!(names.get("fire", |_| panic!("still being read")), Poll::Pending);
        names.poll(|name| Ok(Some(name.len())));
        assert_eq!(names.get("fire", |_| panic!("read already")), Poll::Ready(Some(&4)));
        names.poll(|_| panic!("nothing is left to read"));
    }

    #[test]
    fn what_is_there_is_ready_at_the_first_call_and_read_once() {
        let mut numbers = Background::<i32, i32>::default();
        assert_eq!(numbers.get(&7, |key| Ok(Some(key * 2))), Poll::Ready(Some(&14)));
        assert_eq!(numbers.get(&7, |_| panic!("read already")), Poll::Ready(Some(&14)));
        assert_eq!(numbers.held(&7), Some(&14));
    }

    #[test]
    fn what_the_client_does_not_have_is_not_looked_for_again() {
        let mut names = Background::<String, i32>::default();
        assert_eq!(names.get("nothing", |_| Ok(None)), Poll::Ready(None));
        names.retain(|_, _| false);
        assert_eq!(names.get("nothing", |_| panic!("known to be missing")), Poll::Ready(None));
    }

    #[test]
    fn what_was_dropped_is_read_again() {
        let mut names = Background::<String, i32>::default();
        for (name, value) in [("kept", 1), ("dropped", 2)] {
            assert!(names.get(name, |_| Ok(Some(value))).is_ready());
        }
        names.retain(|name, value| name == "kept" && *value == 1);
        assert_eq!(names.values().collect::<Vec<_>>(), [&1]);
        assert_eq!(names.get("dropped", |_| Ok(Some(3))), Poll::Ready(Some(&3)));
    }
}
