//! Adds the sounds of several programs up to one. It knows nothing about devices or
//! programs, so its tests run anywhere.

#![cfg_attr(not(test), no_std)]

/// The left and the right speaker, at one moment.
pub type Sample = [i16; 2];

/// How many samples each program can have waiting, which is about 170 milliseconds.
pub const ROOM: usize = 8192;

/// What one program still wants to play.
struct Queue {
    samples: [Sample; ROOM],
    start: usize,
    length: usize,
}

impl Queue {
    const EMPTY: Self = Self {
        samples: [[0; 2]; ROOM],
        start: 0,
        length: 0,
    };
}

pub struct Mixer<const PROGRAMS: usize> {
    queues: [Queue; PROGRAMS],
}

impl<const PROGRAMS: usize> Mixer<PROGRAMS> {
    pub const EMPTY: Self = Self {
        queues: [Queue::EMPTY; PROGRAMS],
    };

    /// How many samples of a program wait.
    pub fn waiting(&self, program: usize) -> usize {
        self.queues[program].length
    }

    /// Takes as many samples as there is room for, and returns how many.
    pub fn add(&mut self, program: usize, samples: impl IntoIterator<Item = Sample>) -> usize {
        let queue = &mut self.queues[program];
        let before = queue.length;
        for sample in samples.into_iter().take(ROOM - before) {
            queue.samples[(queue.start + queue.length) % ROOM] = sample;
            queue.length += 1;
        }
        queue.length - before
    }

    /// Forgets the last samples of a program, except this many that come next. Returns how
    /// many it forgot.
    pub fn take_back(&mut self, program: usize, keep: usize) -> usize {
        let queue = &mut self.queues[program];
        let before = queue.length;
        queue.length = before.min(keep);
        before - queue.length
    }

    /// Forgets what a program wanted to play.
    pub fn clear(&mut self, program: usize) {
        self.queues[program].length = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.queues.iter().all(|queue| queue.length == 0)
    }

    /// Whether every program that plays has at least this many samples.
    pub fn all_have(&self, count: usize) -> bool {
        let mut playing = self.queues.iter().filter(|queue| queue.length > 0);
        playing.all(|queue| queue.length >= count)
    }

    /// Fills `output` with the sum of all programs. Those with too little are silent
    /// for the rest, and don't hold up the others.
    pub fn mix(&mut self, output: &mut [Sample]) {
        for (i, place) in output.iter_mut().enumerate() {
            let mut sum = [0_i32; 2];
            for queue in self.queues.iter().filter(|queue| i < queue.length) {
                let sample = queue.samples[(queue.start + i) % ROOM];
                sum[0] += i32::from(sample[0]);
                sum[1] += i32::from(sample[1]);
            }
            // Too loud is better than wrapping around, which is noise.
            *place = sum.map(|side| side.clamp(i16::MIN.into(), i16::MAX.into()) as i16);
        }
        for queue in &mut self.queues {
            let count = queue.length.min(output.len());
            queue.start = (queue.start + count) % ROOM;
            queue.length -= count;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer() -> Box<Mixer<3>> {
        Box::new(Mixer::EMPTY)
    }

    #[test]
    fn adds_programs_up() {
        let mut mixer = mixer();
        mixer.add(0, [[1, 2], [3, 4], [5, 6]]);
        mixer.add(2, [[10, 20]]);
        let mut output = [[9; 2]; 2];
        mixer.mix(&mut output);
        assert_eq!(output, [[11, 22], [3, 4]]);
        assert_eq!((mixer.waiting(0), mixer.waiting(2)), (1, 0));
        assert!(mixer.all_have(1) && !mixer.all_have(2));
        mixer.mix(&mut output);
        assert_eq!(output, [[5, 6], [0, 0]]);
        assert!(mixer.is_empty());
    }

    #[test]
    fn loud_sounds_do_not_wrap_around() {
        let mut mixer = mixer();
        for program in 0..3 {
            mixer.add(program, [[30_000, -30_000]]);
        }
        let mut output = [[0; 2]];
        mixer.mix(&mut output);
        assert_eq!(output, [[i16::MAX, i16::MIN]]);
    }

    #[test]
    fn takes_only_what_fits() {
        let mut mixer = mixer();
        let mut numbers = (0..).map(|i| [(i % 30_000) as i16, 0]);
        assert_eq!(mixer.add(1, numbers.by_ref().take(ROOM - 1)), ROOM - 1);
        assert_eq!(mixer.add(1, [[7, 0]; 5]), 1);
        assert_eq!(mixer.add(1, [[7, 0]]), 0);
        let mut output = [[0; 2]; 100];
        mixer.mix(&mut output);
        assert_eq!(output[99], [99, 0]);
        // This goes past the end of the array, and comes out in order.
        assert_eq!(mixer.add(1, (0..200).map(|i| [i, 1])), 100);
        let mut rest = vec![[0; 2]; ROOM];
        mixer.mix(&mut rest);
        assert_eq!(rest[0], [100, 0]);
        assert_eq!(rest[ROOM - 101], [7, 0]);
        assert_eq!(rest[ROOM - 100], [0, 1]);
        assert_eq!(rest[ROOM - 1], [99, 1]);
    }

    #[test]
    fn takes_back_the_last_ones() {
        let mut mixer = mixer();
        mixer.add(0, [[1, 1], [2, 2], [3, 3]]);
        assert_eq!(mixer.take_back(0, 4), 0);
        assert_eq!(mixer.take_back(0, 1), 2);
        mixer.add(0, [[5, 5]]);
        let mut output = [[0; 2]; 3];
        mixer.mix(&mut output);
        assert_eq!(output, [[1, 1], [5, 5], [0, 0]]);
        assert_eq!(mixer.take_back(0, 0), 0);
    }

    #[test]
    fn forgets() {
        let mut mixer = mixer();
        mixer.add(0, [[1, 1]; 10]);
        mixer.clear(0);
        assert!(mixer.is_empty());
        mixer.add(0, [[2, 2]]);
        let mut output = [[0; 2]; 2];
        mixer.mix(&mut output);
        assert_eq!(output, [[2, 2], [0, 0]]);
    }
}
