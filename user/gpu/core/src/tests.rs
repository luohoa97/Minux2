use crate::{Cleaning, Shape};

const RGBA: u16 = 67;
const DXT1: u16 = 105;

fn flat(format: u16, width: u32, height: u32) -> Shape {
    Shape {
        target: 2,
        format,
        width,
        height,
        depth: 1,
        layers: 1,
        ..Shape::default()
    }
}

#[test]
fn clears_all_levels() {
    let shape = Shape {
        last_level: 2,
        ..flat(RGBA, 8, 2)
    };
    let cleaning = Cleaning::new(shape, 77, 0).unwrap();
    let words = cleaning.words();
    assert_eq!(words.len(), 3 * 13);
    assert_eq!(
        words[..13],
        [12 << 16 | 47, 77, 0, 0, 0, 0, 8, 2, 1, 0, 0, 0, 0]
    );
    assert_eq!(words[26..][..9], [12 << 16 | 47, 77, 2, 0, 0, 0, 2, 1, 1]);
    assert_eq!(cleaning.bytes, 4 * (16 + 4 + 2));
}

#[test]
fn clears_all_layers() {
    let cube = Shape {
        target: 4,
        layers: 6,
        ..flat(RGBA, 4, 4)
    };
    let cleaning = Cleaning::new(cube, 1, 0).unwrap();
    assert_eq!(cleaning.words()[8], 6);
    assert_eq!(cleaning.bytes, 6 * 64);
    let solid = Shape {
        target: 3,
        depth: 4,
        last_level: 1,
        ..flat(RGBA, 4, 4)
    };
    let cleaning = Cleaning::new(solid, 1, 0).unwrap();
    assert_eq!((cleaning.words()[8], cleaning.words()[21]), (4, 2));
    let samples = Shape {
        samples: 4,
        ..flat(RGBA, 4, 4)
    };
    assert_eq!(Cleaning::new(samples, 1, 0).unwrap().bytes, 256);
}

#[test]
fn fills_what_it_cannot_clear() {
    let buffer = Shape {
        bind: 1 << 4,
        ..Shape {
            target: 0,
            ..flat(64, 100, 1)
        }
    };
    let cleaning = Cleaning::new(buffer, 5, 4096).unwrap();
    assert_eq!(
        *cleaning.words(),
        [13 << 16 | 43, 5, 0, 0, 0, 0, 0, 0, 0, 100, 1, 1, 0, 1]
    );
    // It must have enough memory of its own.
    assert!(Cleaning::new(buffer, 5, 99).is_none());
    let staging = Shape {
        bind: 1 << 19,
        ..buffer
    };
    assert!(Cleaning::new(staging, 5, 0).unwrap().words().is_empty());

    let compressed = flat(DXT1, 6, 6);
    let cleaning = Cleaning::new(compressed, 5, 32).unwrap();
    assert_eq!(cleaning.words()[9..12], [6, 6, 1]);
    assert_eq!(cleaning.bytes, 32);
    assert!(Cleaning::new(compressed, 5, 31).is_none());
    let cube = Shape {
        target: 4,
        layers: 6,
        ..compressed
    };
    let cleaning = Cleaning::new(cube, 5, 6 * 32).unwrap();
    assert_eq!(cleaning.words().len(), 6 * 14);
    assert_eq!(cleaning.words()[5 * 14 + 8], 5);
}

#[test]
fn refuses_what_it_does_not_know() {
    // Nothing, a video, and rows as layers.
    assert!(Cleaning::new(flat(0, 4, 4), 1, 4096).is_none());
    assert!(Cleaning::new(flat(166, 4, 4), 1, 4096).is_none());
    let rows = Shape {
        target: 6,
        ..flat(RGBA, 4, 4)
    };
    assert!(Cleaning::new(rows, 1, 4096).is_none());
    assert!(Cleaning::new(flat(RGBA, 0, 4), 1, 4096).is_none());
    assert!(Cleaning::new(flat(RGBA, u32::MAX, 4), 1, 4096).is_none());
}
