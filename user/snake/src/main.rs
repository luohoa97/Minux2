//! Snake. The argument decides where the food is.

#![no_std]
#![no_main]

use abi::Error;
use rt::{
    clock,
    display::{CHARACTER, Color, Rectangle},
    keyboard::Key,
    line,
    shell::{DISPLAY, KEYBOARD},
};
use snake_game::{Direction, Game, Point, Step};

rt::entry!(main);

const WIDTH: usize = 32;
const HEIGHT: usize = 20;

const HEAD: Color = 0x9c_ff_70;
const BODY: Color = 0x3c_b0_43;
const FOOD: Color = 0xff_50_50;
const FIELD: Color = 0x18_1c_24;
const WALL: Color = 0x60_68_78;

/// Around the field, in pixels.
const WALL_WIDTH: u32 = 4;
/// Between the squares.
const GAP: u32 = 1;
/// The row of text with the score, and how much space is left above the field.
const TEXT_ROW: u32 = 1;
const ABOVE: u32 = 3 * CHARACTER.1;

const HELP: &str = "Arrows or WASD steer, P pauses, Q quits";

/// How long a step takes in milliseconds. It gets shorter with every bite.
const SLOWEST: u64 = 150;
const FASTEST: u64 = 70;
const FASTER_BY: u64 = 3;

/// Where things are on the screen, in pixels.
struct Layout {
    left: u32,
    cell: u32,
}

struct Quit;

fn main(seed: usize) -> u64 {
    match run(seed as u64) {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run(mut seed: u64) -> Result<(), Error> {
    let (width, height) = DISPLAY.size()?;
    let (columns, rows) = (WIDTH as u32, HEIGHT as u32);
    let cell = (width / (columns + 2)).min((height - ABOVE) / (rows + 1));
    let layout = Layout {
        left: (width - columns * cell) / 2,
        cell,
    };
    DISPLAY.show_cursor(false)?;
    let mut best = 0;
    while let Ok(score) = layout.play(seed, best)? {
        best = best.max(score);
        // The next game has other food, but still depends on the seed.
        seed = seed.wrapping_add(1);
    }
    Ok(())
}

impl Layout {
    /// Plays one game, and returns its score if there should be another.
    fn play(&self, seed: u64, best: usize) -> Result<Result<usize, Quit>, Error> {
        let mut game = Game::<WIDTH, HEIGHT>::new(seed);
        self.draw_all(&game)?;
        self.write(&game, best, HELP)?;
        // Nothing moves before the player is ready.
        loop {
            match KEYBOARD.read()? {
                key if quits(key) => return Ok(Err(Quit)),
                key => match direction(key) {
                    Some(to) if to != game.direction().opposite() => {
                        game.turn(to);
                        break;
                    }
                    _ => {}
                },
            }
        }

        let mut next = clock();
        loop {
            let faster = FASTER_BY * game.score() as u64;
            next += SLOWEST.saturating_sub(faster).max(FASTEST);
            while let Some(key) = KEYBOARD.read_until(next)? {
                if quits(key) {
                    return Ok(Err(Quit));
                }
                if is_letter(key, b'p') {
                    self.write(&game, best, "Paused. Any key goes on")?;
                    let key = KEYBOARD.read()?;
                    if quits(key) {
                        return Ok(Err(Quit));
                    }
                    self.write(&game, best, HELP)?;
                    next = clock() + SLOWEST;
                }
                if let Some(to) = direction(key) {
                    game.turn(to);
                }
            }

            let neck = game.head();
            let step = game.step();
            if step != Step::Crashed {
                self.draw(neck, BODY)?;
                self.draw(game.head(), HEAD)?;
            }
            let end = match step {
                Step::Moved(left) => {
                    // The head may have gone where the tail was.
                    if left != game.head() {
                        self.draw(left, FIELD)?;
                    }
                    continue;
                }
                Step::Ate => {
                    self.draw_food(&game)?;
                    self.write(&game, best, HELP)?;
                    continue;
                }
                Step::Won => "You won! Enter plays again, Q quits",
                Step::Crashed => "Game over. Enter plays again, Q quits",
            };
            self.write(&game, best, end)?;
            loop {
                match KEYBOARD.read()? {
                    Key::ENTER => return Ok(Ok(game.score())),
                    key if quits(key) => return Ok(Err(Quit)),
                    _ => {}
                }
            }
        }
    }

    fn draw_all(&self, game: &Game<WIDTH, HEIGHT>) -> Result<(), Error> {
        DISPLAY.clear()?;
        let field = Rectangle {
            left: self.left,
            top: ABOVE,
            width: WIDTH as u32 * self.cell,
            height: HEIGHT as u32 * self.cell,
        };
        let wall = Rectangle {
            left: field.left - WALL_WIDTH,
            top: field.top - WALL_WIDTH,
            width: field.width + 2 * WALL_WIDTH,
            height: field.height + 2 * WALL_WIDTH,
        };
        DISPLAY.fill(wall, WALL)?;
        DISPLAY.fill(field, FIELD)?;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let at = Point { x, y };
                if game.is_snake(at) {
                    self.draw(at, BODY)?;
                }
            }
        }
        self.draw(game.head(), HEAD)?;
        self.draw_food(game)
    }

    fn draw_food(&self, game: &Game<WIDTH, HEIGHT>) -> Result<(), Error> {
        match game.food() {
            Some(food) => self.draw(food, FOOD),
            None => Ok(()),
        }
    }

    fn draw(&self, at: Point, color: Color) -> Result<(), Error> {
        let square = Rectangle {
            left: self.left + at.x as u32 * self.cell + GAP,
            top: ABOVE + at.y as u32 * self.cell + GAP,
            width: self.cell - 2 * GAP,
            height: self.cell - 2 * GAP,
        };
        DISPLAY.fill(square, color)
    }

    /// Writes the line above the field.
    fn write(&self, game: &Game<WIDTH, HEIGHT>, best: usize, text: &str) -> Result<(), Error> {
        DISPLAY.move_cursor(self.left.div_ceil(CHARACTER.0), TEXT_ROW)?;
        let score = game.score();
        let best = best.max(score);
        // The spaces cover what was there before.
        let line = line!("Score: {score:<5} Best: {best:<5} {text:<40}");
        DISPLAY.print(line.as_str())
    }
}

fn direction(key: Key) -> Option<Direction> {
    match key {
        Key::UP => Some(Direction::Up),
        Key::DOWN => Some(Direction::Down),
        Key::LEFT => Some(Direction::Left),
        Key::RIGHT => Some(Direction::Right),
        _ if is_letter(key, b'w') => Some(Direction::Up),
        _ if is_letter(key, b's') => Some(Direction::Down),
        _ if is_letter(key, b'a') => Some(Direction::Left),
        _ if is_letter(key, b'd') => Some(Direction::Right),
        _ => None,
    }
}

fn quits(key: Key) -> bool {
    matches!(key, Key::ESCAPE | Key::INTERRUPT) || is_letter(key, b'q')
}

fn is_letter(key: Key, letter: u8) -> bool {
    key.character()
        .is_some_and(|c| c.to_ascii_lowercase() == letter)
}
