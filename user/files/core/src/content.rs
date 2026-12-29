//! What is in files, as pages of memory.
//!
//! A file that fits in one page has just that. Larger ones have a tree of index
//! pages above, which gets another level whenever the file outgrows it. Pages that
//! nobody wrote to don't exist, and read as zeros.

pub const PAGE: usize = 4096;
/// How many numbers of pages fit in an index page.
const ENTRIES: u64 = 1024;
const MAX_HEIGHT: u8 = 3;

/// The largest file. Three levels would allow for more.
pub const MAX_SIZE: u64 = 1 << 40;
const _: () = assert!(MAX_SIZE.div_ceil(PAGE as u64) <= span(MAX_HEIGHT));

/// Where pages come from. They have numbers that count up from 1.
pub trait Memory {
    /// Adds the page with the next number, if there is memory left.
    fn add(&mut self) -> bool;
    fn page(&self, number: u32) -> &[u8; PAGE];
    fn page_mut(&mut self, number: u32) -> &mut [u8; PAGE];
}

/// All pages. Those that a file gives back are used again.
pub struct Pages<M> {
    memory: M,
    count: u32,
    /// The first free one, or 0. Each starts with the number of the next.
    free: u32,
}

/// The pages of one file.
#[derive(Clone, Copy)]
pub struct Content {
    /// 0 if there is none.
    root: u32,
    /// How many levels of index pages there are.
    height: u8,
}

impl Content {
    pub const EMPTY: Self = Self { root: 0, height: 0 };
}

/// How many pages with contents a tree can have.
const fn span(height: u8) -> u64 {
    ENTRIES.pow(height as u32)
}

impl<M: Memory> Pages<M> {
    pub fn new(memory: M) -> Self {
        Self {
            memory,
            count: 0,
            free: 0,
        }
    }

    /// A page of zeros.
    fn allocate(&mut self) -> Option<u32> {
        let number = match self.free {
            0 => {
                let number = self.count.checked_add(1)?;
                if !self.memory.add() {
                    return None;
                }
                self.count = number;
                number
            }
            number => {
                self.free = self.entry(number, 0);
                number
            }
        };
        self.memory.page_mut(number).fill(0);
        Some(number)
    }

    fn release(&mut self, number: u32) {
        self.set_entry(number, 0, self.free);
        self.free = number;
    }

    fn entry(&self, page: u32, i: u64) -> u32 {
        let (entries, _) = self.memory.page(page).as_chunks();
        u32::from_le_bytes(entries[i as usize])
    }

    fn set_entry(&mut self, page: u32, i: u64, value: u32) {
        let (entries, _) = self.memory.page_mut(page).as_chunks_mut();
        entries[i as usize] = value.to_le_bytes();
    }

    /// The page with a certain part of a file, if it exists.
    fn find(&self, content: Content, block: u64) -> Option<u32> {
        if block >= span(content.height) {
            return None;
        }
        let mut page = content.root;
        for level in (0..content.height).rev() {
            if page == 0 {
                return None;
            }
            page = self.entry(page, block / span(level) % ENTRIES);
        }
        (page != 0).then_some(page)
    }

    /// The same, but makes the page if needed. There is none if memory runs out.
    fn find_or_make(&mut self, content: &mut Content, block: u64) -> Option<u32> {
        while block >= span(content.height) {
            if content.root != 0 {
                let above = self.allocate()?;
                self.set_entry(above, 0, content.root);
                content.root = above;
            }
            content.height += 1;
        }
        if content.root == 0 {
            content.root = self.allocate()?;
        }
        let mut page = content.root;
        for level in (0..content.height).rev() {
            let i = block / span(level) % ENTRIES;
            page = match self.entry(page, i) {
                0 => {
                    let new = self.allocate()?;
                    self.set_entry(page, i, new);
                    new
                }
                next => next,
            };
        }
        Some(page)
    }

    /// Gives the bytes in a range to `out`, in order and in parts, with the place
    /// of each part from the start of the range.
    pub fn read(
        &self,
        content: Content,
        offset: u64,
        length: usize,
        mut out: impl FnMut(usize, &[u8]),
    ) {
        for (at, block, start, end) in parts(offset, length) {
            match self.find(content, block) {
                Some(page) => out(at, &self.memory.page(page)[start..end]),
                None => out(at, &[0; PAGE][start..end]),
            }
        }
    }

    /// Has `input` fill in the bytes in a range, like [`Self::read`]. Returns how
    /// many it did before memory ran out.
    pub fn write(
        &mut self,
        content: &mut Content,
        offset: u64,
        length: usize,
        mut input: impl FnMut(usize, &mut [u8]),
    ) -> usize {
        for (at, block, start, end) in parts(offset, length) {
            let Some(page) = self.find_or_make(content, block) else {
                return at;
            };
            input(at, &mut self.memory.page_mut(page)[start..end]);
        }
        length
    }

    /// Drops everything from `size` on, so that it reads as zeros.
    pub fn cut(&mut self, content: &mut Content, size: u64) {
        let page_size = PAGE as u64;
        let used = (size % page_size) as usize;
        if used != 0
            && let Some(page) = self.find(*content, size / page_size)
        {
            self.memory.page_mut(page)[used..].fill(0);
        }
        self.cut_below(content.root, content.height, size.div_ceil(page_size));
        if size == 0 {
            *content = Content::EMPTY;
        }
    }

    /// Releases all but the first `keep` pages with contents, and index pages that
    /// are empty then.
    fn cut_below(&mut self, page: u32, height: u8, keep: u64) {
        if page == 0 || keep >= span(height) {
            return;
        }
        if height > 0 {
            let each = span(height - 1);
            for i in keep / each..ENTRIES {
                let below = self.entry(page, i);
                let keep_below = keep.saturating_sub(i * each);
                self.cut_below(below, height - 1, keep_below);
                if keep_below == 0 {
                    self.set_entry(page, i, 0);
                }
            }
        }
        if keep == 0 {
            self.release(page);
        }
    }
}

/// Splits a range at the ends of pages. Returns where each part is in the range,
/// which page of the file it's in, and where it starts and ends in there.
fn parts(offset: u64, length: usize) -> impl Iterator<Item = (usize, u64, usize, usize)> {
    let mut at = 0;
    core::iter::from_fn(move || {
        if at == length {
            return None;
        }
        let place = offset + at as u64;
        let start = (place % PAGE as u64) as usize;
        let end = PAGE.min(start + (length - at));
        let part = (at, place / PAGE as u64, start, end);
        at += end - start;
        Some(part)
    })
}
