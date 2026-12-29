//! The mouse pointer.

pub const WIDTH: i32 = 12;
pub const HEIGHT: i32 = 19;

const SHAPE: [&[u8; WIDTH as usize]; HEIGHT as usize] = [
    b"#           ",
    b"##          ",
    b"#.#         ",
    b"#..#        ",
    b"#...#       ",
    b"#....#      ",
    b"#.....#     ",
    b"#......#    ",
    b"#.......#   ",
    b"#........#  ",
    b"#.........# ",
    b"#......#####",
    b"#...#..#    ",
    b"#..# #..#   ",
    b"#.#  #..#   ",
    b"##    #..#  ",
    b"#     #..#  ",
    b"       #..# ",
    b"       ###  ",
];

/// The color of a pixel, unless one can see through it.
pub fn pixel(x: i32, y: i32) -> Option<u32> {
    match SHAPE[y as usize][x as usize] {
        b'#' => Some(0),
        b'.' => Some(0xff_ff_ff),
        _ => None,
    }
}
