//! Writes the few commands of virgl that a cube needs. Mesa's driver writes all of them.
//! The numbers are from virglrenderer's `virgl_protocol.h` and `virgl_hw.h`, and from
//! Gallium's `p_defines.h`.

/// Kinds of commands.
const CREATE: u32 = 1;
const BIND: u32 = 2;
const SET_VIEWPORT: u32 = 4;
const SET_FRAMEBUFFER: u32 = 5;
const SET_VERTEX_BUFFERS: u32 = 6;
const CLEAR: u32 = 7;
const DRAW: u32 = 8;
const BIND_SHADER: u32 = 31;

/// Kinds of objects.
const BLEND: u32 = 1;
const RASTERIZER: u32 = 2;
const DEPTH: u32 = 3;
const SHADER: u32 = 4;
const VERTEX_ELEMENTS: u32 = 5;
const SURFACE: u32 = 8;

/// Formats of pixels and vertices.
pub const BGRX: u16 = 2;
pub const DEPTH_24: u16 = 21;
const FOUR_FLOATS: u32 = 31;

/// Kinds of resources, and what they are for.
pub const BUFFER: u8 = 0;
pub const TEXTURE: u8 = 2;
pub const FOR_DEPTH: u32 = 1 << 0;
pub const FOR_DRAWING: u32 = 1 << 1;
pub const FOR_VERTICES: u32 = 1 << 4;

const TRIANGLES: u32 = 4;
const LESS: u32 = 1;

/// How large a vertex is: a position and a color.
pub const VERTEX: usize = 8 * size_of::<f32>();

const VERTEX_SHADER: &str = "VERT
DCL IN[0]
DCL IN[1]
DCL OUT[0], POSITION
DCL OUT[1], COLOR
  0: MOV OUT[1], IN[1]
  1: MOV OUT[0], IN[0]
  2: END
";
const PIXEL_SHADER: &str = "FRAG
DCL IN[0], COLOR, LINEAR
DCL OUT[0], COLOR
  0: MOV OUT[0], IN[0]
  1: END
";

/// Writes commands to memory that the card can read.
pub struct Commands {
    start: *mut u32,
    room: usize,
    count: usize,
}

impl Commands {
    /// # Safety
    /// There must be that many words, and nothing else may use them, as long as this exists.
    pub unsafe fn new(start: *mut u32, room: usize) -> Self {
        Self {
            start,
            room,
            count: 0,
        }
    }

    pub fn bytes(&self) -> u64 {
        (self.count * size_of::<u32>()) as u64
    }

    fn word(&mut self, word: u32) {
        assert!(self.count < self.room);
        // SAFETY: it's inside, and `new` says that nothing else uses it.
        unsafe { self.start.add(self.count).write_volatile(word) };
        self.count += 1;
    }

    fn command(&mut self, kind: u32, object: u32, words: &[u32]) {
        self.word(kind | object << 8 | (words.len() as u32) << 16);
        words.iter().for_each(|word| self.word(*word));
    }

    fn create_and_bind(&mut self, object: u32, words: &[u32]) {
        self.command(CREATE, object, words);
        self.command(BIND, object, &words[..1]);
    }

    fn shader(&mut self, number: u32, kind: u32, text: &str) {
        // The text ends with a zero, and fills whole words.
        let length = text.len() + 1;
        let count = length.div_ceil(4);
        self.word(CREATE | SHADER << 8 | (5 + count as u32) << 16);
        // A guess for how much room the parts of it take, and no outputs into memory.
        for word in [number, kind, length as u32, 300, 0] {
            self.word(word);
        }
        for i in 0..count {
            let byte = |at: usize| text.as_bytes().get(4 * i + at).copied().unwrap_or(0);
            self.word(u32::from_le_bytes([0, 1, 2, 3].map(byte)));
        }
        self.command(BIND_SHADER, 0, &[number, kind]);
    }

    /// Everything that stays the same for all pictures. The resources are the picture, one
    /// for the depth of each pixel, and the vertices.
    pub fn set_up(&mut self, (width, height): (u32, u32), [picture, depth, vertices]: [u32; 3]) {
        let format = [BGRX, DEPTH_24].map(u32::from);
        self.command(CREATE, SURFACE, &[1, picture, format[0], 0, 0]);
        self.command(CREATE, SURFACE, &[2, depth, format[1], 0, 0]);
        self.command(SET_FRAMEBUFFER, 0, &[1, 2, 1]);
        let (first, second) = ([0, 0, 0, FOUR_FLOATS], [16, 0, 0, FOUR_FLOATS]);
        let [a, b, c, d] = first;
        let [e, f, g, h] = second;
        self.create_and_bind(VERTEX_ELEMENTS, &[3, a, b, c, d, e, f, g, h]);
        self.command(SET_VERTEX_BUFFERS, 0, &[VERTEX as u32, 0, vertices]);
        self.shader(4, 0, VERTEX_SHADER);
        self.shader(5, 1, PIXEL_SHADER);
        // All colors get drawn, and nothing shines through.
        let mut blend = [0; 11];
        (blend[0], blend[3]) = (6, 0xf << 27);
        self.create_and_bind(BLEND, &blend);
        self.create_and_bind(DEPTH, &[7, 1 | 1 << 1 | LESS << 2, 0, 0, 0]);
        // Parts outside of the depth are cut off, and pixels count from their middle.
        let mut raster = [0; 9];
        (raster[0], raster[1]) = (8, 1 << 1 | 1 << 29);
        raster[2] = 1f32.to_bits();
        raster[5] = 1f32.to_bits();
        self.create_and_bind(RASTERIZER, &raster);
        let [w, h] = [width, height].map(|side| side as f32 / 2.0);
        // The highest row comes first in memory.
        let view = [w, -h, 0.5, w, h, 0.5].map(f32::to_bits);
        let [a, b, c, d, e, f] = view;
        self.command(SET_VIEWPORT, 0, &[0, a, b, c, d, e, f]);
    }

    /// Fills the picture with a color, and forgets all depths.
    pub fn clear(&mut self, color: [f32; 4]) {
        let [r, g, b, a] = color.map(f32::to_bits);
        let far = 1f64.to_bits();
        let buffers = 1 << 0 | 1 << 2;
        let far = [far as u32, (far >> 32) as u32];
        self.command(CLEAR, 0, &[buffers, r, g, b, a, far[0], far[1], 0]);
    }

    pub fn draw(&mut self, vertices: u32) {
        let last = vertices - 1;
        let words = [0, vertices, TRIANGLES, 0, 1, 0, 0, 0, 0, 0, last, 0];
        self.command(DRAW, 0, &words);
    }
}
