//! A cube, turned and seen from the front.

pub const VERTICES: usize = 36;

/// A position with four parts, as graphics cards want it, and a color.
pub type Vertex = [f32; 8];

/// The colors of the sides. The first one is in front as long as the cube isn't turned.
pub const COLORS: [u32; 6] = [
    0xff_a0_30, 0x30_a0_ff, 0x50_d0_60, 0xf0_50_60, 0xb0_70_f0, 0xf0_e0_50,
];

pub fn color_of(color: u32) -> [f32; 4] {
    let part = |shift: u32| (color >> shift & 0xff) as f32 / 255.0;
    [part(16), part(8), part(0), 1.0]
}

/// How far away the cube is, and what the screen shows of the space around it.
const DISTANCE: f32 = 5.0;
const NEAR: f32 = 2.0;
const FAR: f32 = 8.0;
const ZOOM: f32 = 2.4;

/// The cube after turning it by two angles in radians, for a picture that is so much wider
/// than high.
pub fn cube(turn: f32, tilt: f32, wide: f32) -> impl Iterator<Item = Vertex> {
    let ((s, c), (t, d)) = (sine_and_cosine(turn), sine_and_cosine(tilt));
    let corner = move |side: usize, a: f32, b: f32| {
        // Each side is the first one, turned.
        let [x, y, z] = match side {
            0 => [a, b, -1.0],
            1 => [-a, b, 1.0],
            2 => [a, 1.0, b],
            3 => [a, -1.0, -b],
            4 => [1.0, b, a],
            _ => [-1.0, b, -a],
        };
        let (x, z) = (c * x + s * z, c * z - s * x);
        let (y, z) = (d * y - t * z, d * z + t * y);
        let away = z + DISTANCE;
        // The card divides by the last part. The third one is -1 when near, and 1 when far.
        let depth = ((FAR + NEAR) * away - 2.0 * FAR * NEAR) / (FAR - NEAR);
        let [red, green, blue, alpha] = color_of(COLORS[side]);
        [
            ZOOM * x / wide,
            ZOOM * y,
            depth,
            away,
            red,
            green,
            blue,
            alpha,
        ]
    };
    let corners = [(-1, -1), (1, -1), (1, 1), (-1, -1), (1, 1), (-1, 1)];
    (0..6).flat_map(move |side| corners.map(move |(a, b)| corner(side, a as f32, b as f32)))
}

fn sine_and_cosine(angle: f32) -> (f32, f32) {
    const HALF: f32 = core::f32::consts::PI;
    // Close to zero, few terms are enough.
    let mut angle = angle % (2.0 * HALF);
    if angle > HALF {
        angle -= 2.0 * HALF;
    }
    let square = angle * angle;
    let (mut sine, mut cosine) = (0.0, 0.0);
    let (mut term, mut n) = (1.0, 0.0);
    for _ in 0..9 {
        cosine += term;
        sine += term * angle / (n + 1.0);
        term *= -square / ((n + 1.0) * (n + 2.0));
        n += 2.0;
    }
    (sine, cosine)
}
