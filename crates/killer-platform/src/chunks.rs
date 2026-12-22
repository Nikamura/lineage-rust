//! The pieces of the client's files that the browser build keeps in memory.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A file and the number of one of its pieces.
pub type Piece = (Rc<str>, u64);

/// The pieces a load lacked when it gave up.
#[derive(Default)]
pub struct Ticket(pub Vec<Piece>);

impl Ticket {
    /// Whether trying again gets the load further: nothing it asked for is `on_the_way` any more. A piece that arrived may
    /// have had to make room for others before the load's turn came. Trying again then asks for it once more, while a load
    /// that waited for the piece to be held would wait forever.
    pub fn ready(&self, on_the_way: &HashSet<Piece>) -> bool {
        !self.0.iter().any(|piece| on_the_way.contains(piece))
    }
}

struct Held {
    data: Rc<Vec<u8>>,
    read: u64,
}

/// Up to `limit` bytes. The pieces that nobody has read for the longest time make room for new ones.
pub struct Chunks {
    limit: usize,
    bytes: usize,
    clock: u64,
    held: HashMap<Piece, Held>,
}

impl Chunks {
    pub fn new(limit: usize) -> Self {
        Self { limit, bytes: 0, clock: 0, held: HashMap::new() }
    }

    pub fn contains(&self, piece: &Piece) -> bool {
        self.held.contains_key(piece)
    }

    pub fn get(&mut self, piece: &Piece) -> Option<Rc<Vec<u8>>> {
        self.clock += 1;
        let held = self.held.get_mut(piece)?;
        held.read = self.clock;
        Some(held.data.clone())
    }

    pub fn insert(&mut self, piece: Piece, data: Rc<Vec<u8>>) {
        self.clock += 1;
        self.bytes += data.len();
        if let Some(old) = self.held.insert(piece, Held { data, read: self.clock }) {
            self.bytes -= old.data.len();
        }
        while self.bytes > self.limit {
            let Some(oldest) = self.held.iter().min_by_key(|(_, held)| held.read).map(|(piece, _)| piece.clone()) else { break };
            if let Some(old) = self.held.remove(&oldest) {
                self.bytes -= old.data.len();
            }
        }
    }

    pub fn forget(&mut self, file: &str) {
        self.held.retain(|(name, _), held| {
            let other = **name != *file;
            if !other {
                self.bytes -= held.data.len();
            }
            other
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(file: &str, index: u64) -> Piece {
        (file.into(), index)
    }

    fn holding(limit: usize, pieces: &[(&str, u64)]) -> Chunks {
        let mut chunks = Chunks::new(limit);
        for &(file, index) in pieces {
            chunks.insert(piece(file, index), Rc::new(vec![0; 10]));
        }
        chunks
    }

    #[test]
    fn a_load_is_tried_again_even_if_its_piece_made_room_before_its_turn() {
        let ticket = Ticket(vec![piece("body.ukx", 0), piece("cloak.utx", 3)]);
        let mut on_the_way = HashSet::from([piece("body.ukx", 0), piece("cloak.utx", 3)]);
        assert!(!ticket.ready(&on_the_way));
        on_the_way.remove(&piece("body.ukx", 0));
        assert!(!ticket.ready(&on_the_way), "one of two has come");
        on_the_way.clear();
        let chunks = holding(20, &[("body.ukx", 0), ("cloak.utx", 3), ("other.utx", 0)]);
        assert!(!chunks.contains(&piece("body.ukx", 0)), "it made room for another file");
        assert!(ticket.ready(&on_the_way));
        assert!(Ticket::default().ready(&HashSet::from([piece("body.ukx", 0)])));
    }

    #[test]
    fn a_piece_stored_twice_counts_once() {
        let mut chunks = holding(30, &[("a", 0), ("a", 0), ("a", 0), ("a", 1), ("a", 2)]);
        assert_eq!(chunks.bytes, 30);
        assert!((0..3).all(|index| chunks.contains(&piece("a", index))));
        chunks.insert(piece("a", 3), Rc::new(vec![0; 10]));
        assert_eq!((chunks.bytes, chunks.held.len()), (30, 3));
    }

    #[test]
    fn the_piece_unread_for_the_longest_time_makes_room() {
        let mut chunks = holding(30, &[("a", 0), ("a", 1), ("a", 2)]);
        assert_eq!(chunks.get(&piece("a", 0)).map(|data| data.len()), Some(10));
        assert!(chunks.get(&piece("b", 0)).is_none());
        chunks.insert(piece("b", 0), Rc::new(vec![0; 10]));
        assert!(chunks.contains(&piece("a", 0)) && !chunks.contains(&piece("a", 1)) && chunks.contains(&piece("b", 0)));
    }

    #[test]
    fn a_replaced_file_leaves_no_piece_behind() {
        let mut chunks = holding(100, &[("a", 0), ("b", 0), ("a", 1)]);
        chunks.forget("a");
        assert_eq!((chunks.bytes, chunks.held.len()), (10, 1));
        assert!(chunks.contains(&piece("b", 0)));
    }
}
