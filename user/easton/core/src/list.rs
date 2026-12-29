//! A list with a fixed amount of room.

#[derive(Clone, Copy)]
pub struct List<T, const N: usize> {
    items: [Option<T>; N],
    length: usize,
}

impl<T: Copy + PartialEq, const N: usize> List<T, N> {
    pub const EMPTY: Self = Self {
        items: [None; N],
        length: 0,
    };

    /// Adds an item to the end, and returns whether there was room.
    pub fn push(&mut self, item: T) -> bool {
        let Some(free) = self.items.get_mut(self.length) else {
            return false;
        };
        *free = Some(item);
        self.length += 1;
        true
    }

    pub fn pop(&mut self) -> Option<T> {
        self.length = self.length.checked_sub(1)?;
        self.items[self.length].take()
    }

    pub fn remove(&mut self, item: T) {
        let found = self.iter().position(|other| other == item);
        if let Some(i) = found {
            self.items[i..self.length].rotate_left(1);
            self.pop();
        }
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = T> + ExactSizeIterator {
        self.items[..self.length]
            .iter()
            .map(|item| item.expect("the start of the list is full"))
    }

    pub fn first(&self) -> Option<T> {
        self.items.first().copied().flatten()
    }

    pub fn last(&self) -> Option<T> {
        self.items[self.length.checked_sub(1)?]
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }
}
