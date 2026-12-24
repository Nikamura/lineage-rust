//! A list for collecting much while memory is short. One that grows in a single piece is there twice whenever it moves,
//! and leaves a hole behind that a browser never gives back.

/// How many elements are in one piece.
const BLOCK: usize = 4096;

#[derive(Debug)]
pub struct Blocks<T> {
    /// All of them are full but the last.
    blocks: Vec<Vec<T>>,
}

impl<T> Default for Blocks<T> {
    fn default() -> Self {
        Self { blocks: Vec::new() }
    }
}

impl<T> Blocks<T> {
    pub fn len(&self) -> usize {
        self.blocks.last().map_or(0, |last| (self.blocks.len() - 1) * BLOCK + last.len())
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn push(&mut self, value: T) {
        match self.blocks.last_mut().filter(|last| last.len() < BLOCK) {
            Some(last) => last.push(value),
            None => {
                let mut block = Vec::with_capacity(BLOCK);
                block.push(value);
                self.blocks.push(block);
            }
        }
    }

    /// The elements in one piece, with no more room than they need. Lets go of every block once it is copied.
    pub fn into_vec(self) -> Vec<T> {
        let mut all = Vec::with_capacity(self.len());
        for block in self.blocks { all.extend(block); }
        all
    }
}

impl<T> Extend<T> for Blocks<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, values: I) {
        for value in values { self.push(value); }
    }
}

impl<T> std::ops::Index<usize> for Blocks<T> {
    type Output = T;

    fn index(&self, index: usize) -> &T {
        &self.blocks[index / BLOCK][index % BLOCK]
    }
}

impl<T> IntoIterator for Blocks<T> {
    type Item = T;
    type IntoIter = std::iter::Flatten<std::vec::IntoIter<Vec<T>>>;

    fn into_iter(self) -> Self::IntoIter {
        self.blocks.into_iter().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_holds_the_same_as_a_plain_list() {
        assert!(Blocks::<usize>::default().is_empty() && Blocks::<usize>::default().into_vec().is_empty());
        for count in [1, BLOCK - 1, BLOCK, BLOCK + 1, 3 * BLOCK + 7] {
            let list = || { let mut list = Blocks::default(); list.extend(0..count); list };
            assert_eq!(list().len(), count);
            let whole = list();
            assert!((0..count).all(|index| whole[index] == index));
            let all = list().into_vec();
            assert_eq!((all.capacity(), &all), (count, &(0..count).collect()));
            assert!(list().into_iter().eq(0..count));
        }
    }
}
