//! How the command `system` talks to the service `updates`, which is the only program that
//! may change the versions on the disk.
//!
//! They share a few pages. The service copies what is in there before it looks at it, because
//! the command could change it at any time.

use signed::Refusal;

/// Returns the frame of the page with this number in the shared pages.
pub const PAGE: u64 = 1;
pub const PAGES: usize = 16;
pub const SHARED: usize = PAGES << 12;

/// Returns 24 bytes of a text that says what is installed, from the byte in the first word on.
/// See [`crate::machine::Machine::status`]. The first word has how long the whole text is, and
/// in its upper half a number that changes with it. Asking for the start makes a new text.
pub const STATUS: u64 = 2;
/// Starts a new version. Returns a number for the calls below, which stops working when
/// someone else starts one.
pub const BEGIN: u64 = 3;
/// Whether the store has a file already. The shared pages have its hash. Returns 1 if so.
pub const HAS: u64 = 4;
/// Starts to add a file. The second word is its size.
pub const ADD: u64 = 5;
/// The next part of the file. The second word says how long it is. All but the last must have
/// whole blocks.
pub const PART: u64 = 6;
/// The file is complete. The shared pages have its hash then.
pub const END: u64 = 7;
/// Makes the new version from the [recipe](crate::recipe) in the shared pages. The second word
/// says how long that is.
pub const COMMIT: u64 = 8;
/// Makes an installed version the next one. The word is its ID as a number, or 0 for the one
/// from before. Returns the ID.
pub const CHOOSE: u64 = 9;

/// Why something didn't work. 0 means that it did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The disk or its driver doesn't work.
    Broken = 1,
    /// What is on the disk makes no sense.
    Damaged,
    Full,
    /// Minux didn't start from a disk with versions.
    NoDisk,
    /// It did, but that disk is from before there were updates.
    TooOld,
    /// The caller makes no sense.
    Nonsense,
    /// Someone else started an update.
    Replaced,
    /// Nobody said yet which key to trust.
    NoKey,
    /// There is no such version, or none from before.
    NoVersion,
    /// A file of the new version isn't in the store.
    Missing,
    /// The signature isn't right, see [`Refusal`].
    BadSignature,
    Untrusted,
    Different,
    Older,
}

impl Problem {
    pub fn from_label(label: u64) -> Option<Self> {
        const ALL: [Problem; 14] = [
            Problem::Broken,
            Problem::Damaged,
            Problem::Full,
            Problem::NoDisk,
            Problem::TooOld,
            Problem::Nonsense,
            Problem::Replaced,
            Problem::NoKey,
            Problem::NoVersion,
            Problem::Missing,
            Problem::BadSignature,
            Problem::Untrusted,
            Problem::Different,
            Problem::Older,
        ];
        ALL.into_iter().find(|problem| *problem as u64 == label)
    }
}

impl core::fmt::Display for Problem {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        let refusal = match self {
            Self::BadSignature => Refusal::Nonsense,
            Self::Untrusted => Refusal::Untrusted,
            Self::Different => Refusal::Different,
            Self::Older => Refusal::Older,
            _ => {
                return f.write_str(match self {
                    Self::Broken => "the disk doesn't work",
                    Self::Damaged => "the disk with the system is damaged",
                    Self::Full => "the disk with the system is full",
                    Self::NoDisk => "Minux didn't start from a disk that can be updated",
                    Self::TooOld => {
                        "the disk with the system is from an older Minux. \
                         Start it with `cargo xtask` once more"
                    }
                    Self::Replaced => "someone else started an update",
                    Self::NoKey => "nobody said yet which key to trust",
                    Self::NoVersion => "there is no such version",
                    Self::Missing => "a file is missing",
                    _ => "that makes no sense",
                });
            }
        };
        refusal.fmt(f)
    }
}

impl From<Refusal> for Problem {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Nonsense => Self::BadSignature,
            Refusal::Untrusted => Self::Untrusted,
            Refusal::Different => Self::Different,
            Refusal::Older => Self::Older,
        }
    }
}

impl From<ext2::Problem> for Problem {
    fn from(problem: ext2::Problem) -> Self {
        match problem {
            ext2::Problem::Broken => Self::Broken,
            ext2::Problem::Full => Self::Full,
            _ => Self::Damaged,
        }
    }
}

impl From<ext2::Broken> for Problem {
    fn from(_: ext2::Broken) -> Self {
        Self::Broken
    }
}

impl From<crate::fat::Problem> for Problem {
    fn from(problem: crate::fat::Problem) -> Self {
        match problem {
            crate::fat::Problem::Broken => Self::Broken,
            crate::fat::Problem::Full => Self::Full,
            crate::fat::Problem::Damaged => Self::Damaged,
        }
    }
}
