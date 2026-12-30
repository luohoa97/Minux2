//! What the graphics card has to do before a downloaded program gets a new resource.
//!
//! The card's memory isn't empty: a new texture can still show what another program drew there
//! before. virglrenderer doesn't clear it, and doesn't say that it's like that. So the driver
//! puts its own commands right behind the one that makes the resource, in the context of the
//! program and before any of the program's own commands could name it. If one of ours fails, the
//! card ignores everything from that context from then on, so the program sees nothing.
//!
//! Textures get zeros. The card can't do that for buffers and compressed textures, so those get
//! what is in the program's own memory for them.

#![no_std]

#[cfg(test)]
mod tests;

/// How many words of commands one resource can take. They fit into a page with a header.
pub const MOST_WORDS: usize = (4096 - 32) / 4;

/// How much of the card's memory a downloaded program can have.
pub const MOST_BYTES: u64 = 1 << 30;

/// What a resource is like. All numbers are those of virgl.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub target: u8,
    pub format: u16,
    pub bind: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub layers: u32,
    pub last_level: u32,
    pub samples: u32,
}

// Kinds of resources.
const BUFFER: u8 = 0;
const LINE: u8 = 1;
const FLAT: u8 = 2;
const SOLID: u8 = 3;
const CUBE: u8 = 4;
const RECTANGLE: u8 = 5;
const LAYERS: u8 = 7;
const CUBES: u8 = 8;

/// Buffers for exactly one of these are only in memory that starts with zeros, or in the
/// program's own.
const NOT_ON_CARD: [u32; 2] = [1 << 17, 1 << 19];

const CLEAR_TEXTURE: u32 = 47;
const CLEAR_WORDS: u32 = 12;
const TRANSFER: u32 = 43;
const TRANSFER_WORDS: u32 = 13;
const TO_CARD: u32 = 1;

/// Pixels come in blocks of this many, which take so many bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Blocks {
    width: u32,
    height: u32,
    bytes: u32,
}

impl Blocks {
    const fn new(width: u32, height: u32, bytes: u32) -> Self {
        Self {
            width,
            height,
            bytes,
        }
    }

    fn is_compressed(self) -> bool {
        self.width > 1
    }

    fn size(self, width: u32, height: u32) -> u64 {
        let count = u64::from(width.div_ceil(self.width)) * u64::from(height.div_ceil(self.height));
        count * u64::from(self.bytes)
    }
}

/// The formats that Mesa uses for textures, by virgl's numbers. Others, such as those of videos,
/// aren't for downloaded programs. Cards keep 3 values as 4.
fn blocks(format: u16) -> Option<Blocks> {
    /// ASTC, by its numbers.
    const ASTC: [(u32, u32); 14] = [
        (4, 4),
        (5, 4),
        (5, 5),
        (6, 5),
        (6, 6),
        (8, 5),
        (8, 6),
        (8, 8),
        (10, 5),
        (10, 6),
        (10, 8),
        (10, 10),
        (12, 10),
        (12, 12),
    ];
    let bytes = match format {
        9..=11 | 23 | 64 | 74 | 130 | 139 | 147 | 148 | 150 | 177 | 181 | 201..=203 => 1,
        205..=207 | 312 => 1,
        5..=7 | 12 | 13 | 16 | 48 | 56 | 65 | 75 | 91 | 95 | 96 | 122 | 135 | 141 | 142 => 2,
        149 | 151 | 152 | 154..=156 | 158 | 178 | 182 | 185 | 189 | 204 | 208..=211 => 2,
        213..=215 | 254 | 263 | 264 | 311 | 313 | 319..=321 => 2,
        1..=4 | 8 | 17..=22 | 28 | 49 | 57 | 66..=68 | 76 | 77 | 92 | 97..=104 | 121 => 4,
        124 | 125 | 131 | 134 | 140 | 153 | 157 | 159 | 160 | 162 | 173 | 176 | 179 | 180 => 4,
        183 | 184 | 186 | 190 | 193 | 197 | 212 | 216..=219 | 221..=223 | 225 => 4,
        229..=233 | 253 | 265..=268 | 308 => 4,
        29 | 50 | 51 | 58 | 59 | 93 | 94 | 126 | 161 | 187 | 188 | 191 | 192 | 194 | 198 => 8,
        220 | 224 | 234..=238 => 8,
        30 | 31 | 195 | 196 | 199 | 200 | 239..=241 => 16,
        105 | 106 | 109 | 110 | 113 | 114 | 143 | 144 | 226 | 269..=272 | 275 | 276 => {
            return Some(Blocks::new(4, 4, 8));
        }
        107 | 108 | 111 | 112 | 115 | 116 | 145 | 146 | 255..=258 | 273 | 274 | 277 | 278 => {
            return Some(Blocks::new(4, 4, 16));
        }
        279..=306 => {
            let (width, height) = ASTC[usize::from(format - 279) % ASTC.len()];
            return Some(Blocks::new(width, height, 16));
        }
        _ => return None,
    };
    Some(Blocks::new(1, 1, bytes))
}

/// The commands for one resource, and how much of the card's memory that takes.
pub struct Cleaning {
    words: [u32; MOST_WORDS],
    count: usize,
    pub bytes: u64,
}

impl Cleaning {
    /// Fails if a downloaded program can't have such a resource. `memory` is how many bytes of
    /// the program's own there are for it.
    pub fn new(shape: Shape, number: u32, memory: u64) -> Option<Self> {
        let mut this = Self {
            words: [0; MOST_WORDS],
            count: 0,
            bytes: 0,
        };
        let Shape { width, height, .. } = shape;
        if width == 0 {
            return None;
        }
        if shape.target == BUFFER {
            this.bytes = width.into();
            if !NOT_ON_CARD.contains(&shape.bind) {
                if this.bytes > memory {
                    return None;
                }
                this.copy(number, 0, 0, [width, 1, 1])?;
            }
            return Some(this);
        }
        let blocks = blocks(shape.format)?;
        // Larger ones fail anyway, and this can't overflow.
        const MOST: u32 = 1 << 15;
        let sides = [width, height, shape.depth, shape.layers];
        if sides.iter().any(|side| !(1..=MOST).contains(side)) || shape.last_level >= 16 {
            return None;
        }
        for level in 0..=shape.last_level {
            let small = |side: u32| (side >> level).max(1);
            let (width, height) = (small(width), small(height));
            // How deep it is, or how many layers it has.
            let depth = match shape.target {
                LINE | FLAT | RECTANGLE => 1,
                SOLID => small(shape.depth),
                CUBE => 6,
                LAYERS | CUBES => shape.layers,
                // Rows are layers for some cards, and not for others. Nobody needs those.
                _ => return None,
            };
            let layer = blocks.size(width, height);
            this.bytes += layer * u64::from(depth) * u64::from(shape.samples.max(1));
            if !blocks.is_compressed() {
                let place = [number, level, 0, 0, 0, width, height, depth];
                this.add(CLEAR_TEXTURE | CLEAR_WORDS << 16)?;
                for word in place.into_iter().chain([0; 4]) {
                    this.add(word)?;
                }
                continue;
            }
            // The sides of a cube only go one by one.
            let (times, depth) = match shape.target {
                CUBE => (depth, 1),
                _ => (1, depth),
            };
            if shape.samples > 1 || layer * u64::from(depth) > memory {
                return None;
            }
            for z in 0..times {
                this.copy(number, level, z, [width, height, depth])?;
            }
        }
        Some(this)
    }

    /// Copies one level from the start of the program's memory for this resource.
    fn copy(&mut self, number: u32, level: u32, z: u32, size: [u32; 3]) -> Option<()> {
        let [width, height, depth] = size;
        self.add(TRANSFER | TRANSFER_WORDS << 16)?;
        // The zeros after the level are the use, and that rows and layers have no gaps.
        let place = [number, level, 0, 0, 0, 0, 0, z, width, height, depth];
        for word in place.into_iter().chain([0, TO_CARD]) {
            self.add(word)?;
        }
        Some(())
    }

    fn add(&mut self, word: u32) -> Option<()> {
        *self.words.get_mut(self.count)? = word;
        self.count += 1;
        Some(())
    }

    /// There are none if the resource isn't on the card.
    pub fn words(&self) -> &[u32] {
        &self.words[..self.count]
    }
}
