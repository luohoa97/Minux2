//! Snake, in a window or in the shell's terminal. A number as the argument decides
//! where the food is.

#![no_std]
#![no_main]

mod view;

use abi::Error;
use commands::{Arguments, Snake};
use core::ffi::CStr;
use minux_libc::text;
use rt::{clock, display::Color, keyboard::Key, line, start};
use snake_game::{Direction, Game, Point, Step};
use view::View;

rt::entry!(main);

const WIDTH: usize = 32;
const HEIGHT: usize = 20;

type Field = Game<WIDTH, HEIGHT>;

const HEAD: Color = 0x9c_ff_70;
const BODY: Color = 0x3c_b0_43;
const FOOD: Color = 0xff_50_50;
const FIELD: Color = 0x18_1c_24;
const WALL: Color = 0x60_68_78;

const HELP: &str = "Arrows or WASD steer, P pauses, Q quits";

/// How long a step takes in milliseconds. It gets shorter with every bite.
const SLOWEST: u64 = 150;
const FASTEST: u64 = 70;
const FASTER_BY: u64 = 3;

struct Quit;

fn main(_: usize) -> u64 {
    let words = || start::page().arguments().skip(1).map(CStr::to_bytes);
    let Ok(Snake { seed }) = Snake::from_words(words()) else {
        // SAFETY: nothing else ran yet, and there is one thread.
        let Ok((mut results, mut problems)) = (unsafe { text::start() }) else {
            return 2;
        };
        let read = commands::read::<Snake>(words(), &mut results, &mut problems);
        return read.err().unwrap_or_default();
    };
    // Without a number, every game is different.
    let seed = seed.unwrap_or_else(clock);
    match View::open().and_then(|mut view| view.run(seed)) {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

impl View {
    fn run(&mut self, mut seed: u64) -> Result<(), Error> {
        let mut best = 0;
        while let Ok(score) = self.play(seed, best)? {
            best = best.max(score);
            // The next game has other food, but still depends on the seed.
            seed = seed.wrapping_add(1);
        }
        self.close()
    }

    /// Plays one game, and returns its score if there should be another.
    fn play(&mut self, seed: u64, best: usize) -> Result<Result<usize, Quit>, Error> {
        let mut game = Field::new(seed);
        self.draw_all(&game)?;
        self.write(&game, best, HELP)?;
        // Nothing moves before the player is ready.
        loop {
            match self.read()? {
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
            while let Some(key) = self.read_until(next)? {
                if quits(key) {
                    return Ok(Err(Quit));
                }
                if is_letter(key, b'p') {
                    self.write(&game, best, "Paused. Any key goes on")?;
                    let key = self.read()?;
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
                match self.read()? {
                    Key::ENTER => return Ok(Ok(game.score())),
                    key if quits(key) => return Ok(Err(Quit)),
                    _ => {}
                }
            }
        }
    }

    fn draw_all(&mut self, game: &Field) -> Result<(), Error> {
        self.draw_empty_field()?;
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

    fn draw_food(&mut self, game: &Field) -> Result<(), Error> {
        match game.food() {
            Some(food) => self.draw(food, FOOD),
            None => Ok(()),
        }
    }

    /// Writes the line above the field.
    fn write(&mut self, game: &Field, best: usize, text: &str) -> Result<(), Error> {
        let score = game.score();
        let best = best.max(score);
        // The spaces cover what was there before.
        self.write_line(line!("Score: {score:<5} Best: {best:<5} {text:<40}").as_str())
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
    matches!(key, Key::ESCAPE | Key::INTERRUPT | Key::CLOSE) || is_letter(key, b'q')
}

fn is_letter(key: Key, letter: u8) -> bool {
    key.character()
        .is_some_and(|c| c.to_ascii_lowercase() == letter)
}
