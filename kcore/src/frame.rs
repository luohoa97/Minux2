//! Physical memory in 4 KiB frames.

use core::ops::Range;

pub const FRAME_SIZE: u64 = 4096;

/// A physical frame, by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame(usize);

impl Frame {
    /// The frame that contains a physical address.
    pub const fn containing(address: u64) -> Self {
        Self((address / FRAME_SIZE) as usize)
    }

    pub const fn number(number: usize) -> Self {
        Self(number)
    }

    pub const fn index(self) -> usize {
        self.0
    }

    /// The physical address of the frame's first byte.
    pub const fn address(self) -> u64 {
        self.0 as u64 * FRAME_SIZE
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum State {
    /// Not the allocator's to give out: firmware, devices, holes, the kernel.
    Reserved,
    Free,
    Allocated,
}

#[derive(Debug, PartialEq, Eq)]
pub struct NotAllocated;

/// Hands out frames, tracking the state of every one.
pub struct FrameAllocator<'a> {
    states: &'a mut [State],
    /// Every frame below this one is known not to be free.
    search_from: usize,
}

impl<'a> FrameAllocator<'a> {
    /// Starts with every frame reserved. `states` has one entry per frame,
    /// starting at physical address 0.
    pub fn new(states: &'a mut [State]) -> Self {
        states.fill(State::Reserved);
        Self {
            states,
            search_from: 0,
        }
    }

    /// Makes reserved frames available. Frames in any other state, or past the
    /// end of the table, are left alone.
    pub fn release(&mut self, frames: Range<usize>) {
        let end = frames.end.min(self.states.len());
        for number in frames.start..end {
            if self.states[number] == State::Reserved {
                self.states[number] = State::Free;
                self.search_from = self.search_from.min(number);
            }
        }
    }

    /// Takes a free frame. Its contents are whatever was there before.
    pub fn allocate(&mut self) -> Option<Frame> {
        while self.search_from < self.states.len() {
            let number = self.search_from;
            self.search_from += 1;
            if self.states[number] == State::Free {
                self.states[number] = State::Allocated;
                return Some(Frame(number));
            }
        }
        None
    }

    /// Gives an allocated frame back.
    pub fn free(&mut self, frame: Frame) -> Result<(), NotAllocated> {
        match self.states.get_mut(frame.0) {
            Some(state @ State::Allocated) => {
                *state = State::Free;
                self.search_from = self.search_from.min(frame.0);
                Ok(())
            }
            _ => Err(NotAllocated),
        }
    }

    /// Ends allocation, and calls `f` with every run of free frames.
    pub fn finish(self, mut f: impl FnMut(Range<usize>)) {
        let mut start = 0;
        for run in self.states.chunk_by(|a, b| a == b) {
            if run[0] == State::Free {
                f(start..start + run.len());
            }
            start += run.len();
        }
    }

    /// How many frames are free. Looks at every frame.
    pub fn count_free(&self) -> usize {
        self.states.iter().filter(|&&s| s == State::Free).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_out_only_released_frames() {
        let mut states = [State::Free; 8];
        let mut frames = FrameAllocator::new(&mut states);
        assert_eq!(frames.allocate(), None);

        frames.release(2..4);
        frames.release(7..100);
        assert_eq!(frames.count_free(), 3);
        assert_eq!(frames.allocate(), Some(Frame(2)));
        assert_eq!(frames.allocate(), Some(Frame(3)));
        assert_eq!(frames.allocate(), Some(Frame(7)));
        assert_eq!(frames.allocate(), None);
    }

    #[test]
    fn reuses_a_freed_frame_once() {
        let mut states = [State::Reserved; 4];
        let mut frames = FrameAllocator::new(&mut states);
        frames.release(0..4);
        let first = frames.allocate().unwrap();
        frames.allocate().unwrap();
        assert_eq!(frames.free(first), Ok(()));
        assert_eq!(frames.free(first), Err(NotAllocated));
        assert_eq!(frames.allocate(), Some(first));
        assert_ne!(frames.allocate(), Some(first));
    }

    #[test]
    fn releasing_does_not_free_allocated_frames() {
        let mut states = [State::Reserved; 2];
        let mut frames = FrameAllocator::new(&mut states);
        frames.release(0..1);
        let frame = frames.allocate().unwrap();
        frames.release(0..2);
        assert_ne!(frames.allocate(), Some(frame));
        assert_eq!(frames.allocate(), None);
    }

    #[test]
    fn finishing_returns_what_is_free() {
        let mut states = [State::Reserved; 8];
        let mut frames = FrameAllocator::new(&mut states);
        frames.release(1..5);
        frames.release(7..8);
        frames.allocate().unwrap();
        let mut runs = [const { 0..0 }; 2];
        let mut next = runs.iter_mut();
        frames.finish(|run| *next.next().unwrap() = run);
        assert_eq!(runs, [2..5, 7..8]);
    }

    #[test]
    fn addresses_round_down_to_frames() {
        assert_eq!(Frame::containing(0x1fff), Frame(1));
        assert_eq!(Frame(3).address(), 0x3000);
    }
}

/// Each proof starts from any state that satisfies `valid`, runs one operation
/// with any arguments, and shows that the result is valid too. So the
/// properties hold after any sequence of operations, on a table of `FRAMES`.
#[cfg(kani)]
mod proofs {
    use super::*;

    const FRAMES: usize = 16;

    fn valid(frames: &FrameAllocator) -> bool {
        let end = frames.search_from;
        end <= frames.states.len() && frames.states[..end].iter().all(|&s| s != State::Free)
    }

    fn any_allocator(states: &mut [State; FRAMES]) -> FrameAllocator<'_> {
        let frames = FrameAllocator {
            states,
            search_from: kani::any(),
        };
        kani::assume(valid(&frames));
        frames
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn new_reserves_everything() {
        let mut states: [State; FRAMES] = kani::any();
        let frames = FrameAllocator::new(&mut states);
        assert!(valid(&frames));
        assert!(frames.states.iter().all(|&s| s == State::Reserved));
    }

    /// No frame is allocated twice: allocation only returns a frame that was
    /// free, marks it, and touches nothing else.
    #[kani::proof]
    #[kani::unwind(17)]
    fn allocate_returns_a_frame_that_was_free() {
        let before: [State; FRAMES] = kani::any();
        let mut states = before;
        let mut frames = any_allocator(&mut states);
        let result = frames.allocate();
        assert!(valid(&frames));

        kani::cover!(result.is_some());
        kani::cover!(result.is_none());
        let other: usize = kani::any_where(|&i| i < FRAMES);
        match result {
            Some(Frame(number)) => {
                assert!(before[number] == State::Free);
                assert!(states[number] == State::Allocated);
                assert!(other == number || states[other] == before[other]);
            }
            None => {
                assert!(before[other] != State::Free);
                assert!(states[other] == before[other]);
            }
        }
    }

    /// Only an allocated frame can be freed, and only that frame changes.
    #[kani::proof]
    #[kani::unwind(17)]
    fn free_accepts_only_allocated_frames() {
        let before: [State; FRAMES] = kani::any();
        let mut states = before;
        let mut frames = any_allocator(&mut states);
        let number: usize = kani::any();
        let result = frames.free(Frame(number));
        assert!(valid(&frames));

        kani::cover!(result.is_ok());
        let was_allocated = number < FRAMES && before[number] == State::Allocated;
        assert!(result.is_ok() == was_allocated);
        let other: usize = kani::any_where(|&i| i < FRAMES);
        if result.is_ok() && other == number {
            assert!(states[other] == State::Free);
        } else {
            assert!(states[other] == before[other]);
        }
    }

    /// Releasing memory never frees a frame that is in use.
    #[kani::proof]
    #[kani::unwind(17)]
    fn release_changes_only_reserved_frames() {
        let before: [State; FRAMES] = kani::any();
        let mut states = before;
        let mut frames = any_allocator(&mut states);
        let range = kani::any::<usize>()..kani::any::<usize>();
        frames.release(range.clone());
        assert!(valid(&frames));

        let other: usize = kani::any_where(|&i| i < FRAMES);
        if before[other] == State::Reserved && range.contains(&other) {
            assert!(states[other] == State::Free);
        } else {
            assert!(states[other] == before[other]);
        }
    }
}
