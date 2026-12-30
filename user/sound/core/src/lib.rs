//! Adds the sounds of several programs up to one, each as loud as it should be. It knows nothing about devices or
//! programs, so its tests run anywhere.

#![cfg_attr(not(test), no_std)]

/// The left and the right speaker, at one moment.
pub type Sample = [i16; 2];

/// How many samples each program can have waiting, which is about 170 milliseconds.
pub const ROOM: usize = 8192;

/// How loud something is, where [`FULL`] changes nothing. The numbers are like those of
/// PulseAudio, which desktops use: people hear equal steps as equal, so half of it is an eighth
/// of the amplitude.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub level: u32,
    pub muted: bool,
}

pub const FULL: u32 = 1 << 16;
/// Louder than that only distorts.
pub const LOUDEST: u32 = FULL / 2 * 3;

impl Volume {
    pub const DEFAULT: Self = Self {
        level: FULL,
        muted: false,
    };

    /// What to multiply samples with, times [`FULL`]. At most 3.375 times that.
    fn factor(self) -> i64 {
        if self.muted {
            return 0;
        }
        let level = u64::from(self.level.min(LOUDEST));
        (level * level * level >> 32) as i64
    }
}

/// A factor that changes a little with each sample, because a jump would be a click.
#[derive(Clone, Copy)]
struct Slope {
    from: i64,
    to: i64,
}

impl Slope {
    const FULL: Self = Self {
        from: FULL as i64,
        to: FULL as i64,
    };

    fn at(self, i: usize, count: usize) -> i64 {
        self.from + (self.to - self.from) * (i as i64 + 1) / count as i64
    }

    fn times(self, sample: i64, i: usize, count: usize) -> i64 {
        sample * self.at(i, count) >> 16
    }
}

/// What one program still wants to play.
struct Queue {
    samples: [Sample; ROOM],
    start: usize,
    length: usize,
    slope: Slope,
}

impl Queue {
    const EMPTY: Self = Self {
        samples: [[0; 2]; ROOM],
        start: 0,
        length: 0,
        slope: Slope::FULL,
    };
}

pub struct Mixer<const PROGRAMS: usize> {
    queues: [Queue; PROGRAMS],
    /// For all of them together.
    slope: Slope,
}

impl<const PROGRAMS: usize> Mixer<PROGRAMS> {
    pub const EMPTY: Self = Self {
        queues: [Queue::EMPTY; PROGRAMS],
        slope: Slope::FULL,
    };

    /// How loud everything is.
    pub fn set_volume(&mut self, volume: Volume) {
        self.slope.to = volume.factor();
    }

    /// How loud a program is, if everything is at [`FULL`].
    pub fn set_program_volume(&mut self, program: usize, volume: Volume) {
        let queue = &mut self.queues[program];
        queue.slope.to = volume.factor();
        if queue.length == 0 {
            // Nobody hears the jump.
            queue.slope.from = queue.slope.to;
        }
    }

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
        let count = output.len();
        for (i, place) in output.iter_mut().enumerate() {
            let mut sum = [0_i64; 2];
            for queue in self.queues.iter().filter(|queue| i < queue.length) {
                let sample = queue.samples[(queue.start + i) % ROOM];
                for (side, sample) in sum.iter_mut().zip(sample) {
                    *side += queue.slope.times(sample.into(), i, count);
                }
            }
            // Too loud is better than wrapping around, which is noise.
            *place = sum.map(|side| {
                let side = self.slope.times(side, i, count);
                side.clamp(i16::MIN.into(), i16::MAX.into()) as i16
            });
        }
        self.slope.from = self.slope.to;
        for queue in &mut self.queues {
            let count = queue.length.min(output.len());
            queue.start = (queue.start + count) % ROOM;
            queue.length -= count;
            queue.slope.from = queue.slope.to;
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
    fn volumes_multiply() {
        let mut mixer = mixer();
        let half = Volume {
            level: FULL / 2,
            muted: false,
        };
        mixer.set_program_volume(0, half);
        mixer.add(0, [[8000, -8000]; 3]);
        mixer.add(1, [[80, 80]; 3]);
        let mut output = [[0; 2]; 1];
        mixer.mix(&mut output);
        assert_eq!(output, [[1080, -920]]);
        mixer.set_volume(half);
        mixer.mix(&mut output);
        assert_eq!(output, [[135, -115]]);
        mixer.set_volume(Volume {
            muted: true,
            ..half
        });
        mixer.mix(&mut output);
        assert_eq!(output, [[0, 0]]);
        assert!(mixer.is_empty());
    }

    #[test]
    fn a_new_volume_comes_slowly() {
        let mut mixer = mixer();
        mixer.add(0, [[1000, 1000]; 8]);
        mixer.set_volume(Volume {
            level: 0,
            muted: false,
        });
        let mut output = [[0; 2]; 4];
        mixer.mix(&mut output);
        assert_eq!(output.map(|sample| sample[0]), [750, 500, 250, 0]);
        mixer.mix(&mut output);
        assert_eq!(output, [[0; 2]; 4]);
    }

    #[test]
    fn nothing_is_louder_than_the_loudest() {
        let mut mixer = mixer();
        mixer.set_program_volume(
            0,
            Volume {
                level: u32::MAX,
                muted: false,
            },
        );
        mixer.add(0, [[1000, 20_000]]);
        let mut output = [[0; 2]];
        mixer.mix(&mut output);
        assert_eq!(output, [[3375, i16::MAX]]);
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
