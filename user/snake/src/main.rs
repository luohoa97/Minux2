//! Snake. The argument decides where the food is, and says whether it runs in a
//! window. See [`rt::shell`].

#![no_std]
#![no_main]

use abi::Error;
use rt::{
    clock,
    display::{CHARACTER, Color, Rectangle},
    keyboard::Key,
    line,
    shell::{COMPOSITOR, DISPLAY, HANG, IN_WINDOW, KEYBOARD, MEMORY, SPACE},
};
use snake_game::{Direction, Game, Point, Step};
use window::{Options, Terminal};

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

/// Of the window. The text needs 70 columns.
const WINDOW_SIZE: (u32, u32) = (560, 392);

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

fn main(argument: usize) -> u64 {
    let argument = argument as u64;
    let result =
        open(argument & IN_WINDOW != 0).and_then(|mut terminal| match argument & !IN_WINDOW {
            HANG => hang(&mut terminal),
            seed => run(&mut terminal, seed),
        });
    match result {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn open(in_window: bool) -> Result<Terminal, Error> {
    if !in_window {
        return Ok(Terminal::Screen {
            display: DISPLAY,
            keyboard: KEYBOARD,
        });
    }
    let options = Options {
        compositor: COMPOSITOR,
        space: SPACE,
        memory: MEMORY,
        title: "Snake",
        size: WINDOW_SIZE,
    };
    // SAFETY: this is the only one.
    unsafe { Terminal::open(options) }
}

/// Uses the CPU, but reads no events.
fn hang(terminal: &mut Terminal) -> ! {
    let _ = terminal.print("This program hangs on purpose.");
    let _ = terminal.read_until(0);
    loop {
        core::hint::black_box(());
    }
}

fn run(terminal: &mut Terminal, mut seed: u64) -> Result<(), Error> {
    let (width, height) = terminal.size()?;
    let (columns, rows) = (WIDTH as u32, HEIGHT as u32);
    let cell = (width / (columns + 2)).min((height - ABOVE) / (rows + 1));
    let layout = Layout {
        left: (width - columns * cell) / 2,
        cell,
    };
    terminal.show_cursor(false)?;
    let mut best = 0;
    while let Ok(score) = layout.play(terminal, seed, best)? {
        best = best.max(score);
        // The next game has other food, but still depends on the seed.
        seed = seed.wrapping_add(1);
    }
    terminal.close()
}

impl Layout {
    /// Plays one game, and returns its score if there should be another.
    fn play(
        &self,
        terminal: &mut Terminal,
        seed: u64,
        best: usize,
    ) -> Result<Result<usize, Quit>, Error> {
        let mut game = Game::<WIDTH, HEIGHT>::new(seed);
        self.draw_all(terminal, &game)?;
        self.write(terminal, &game, best, HELP)?;
        // Nothing moves before the player is ready.
        loop {
            match terminal.read()? {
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
            while let Some(key) = terminal.read_until(next)? {
                if quits(key) {
                    return Ok(Err(Quit));
                }
                if is_letter(key, b'p') {
                    self.write(terminal, &game, best, "Paused. Any key goes on")?;
                    let key = terminal.read()?;
                    if quits(key) {
                        return Ok(Err(Quit));
                    }
                    self.write(terminal, &game, best, HELP)?;
                    next = clock() + SLOWEST;
                }
                if let Some(to) = direction(key) {
                    game.turn(to);
                }
            }

            let neck = game.head();
            let step = game.step();
            if step != Step::Crashed {
                self.draw(terminal, neck, BODY)?;
                self.draw(terminal, game.head(), HEAD)?;
            }
            let end = match step {
                Step::Moved(left) => {
                    // The head may have gone where the tail was.
                    if left != game.head() {
                        self.draw(terminal, left, FIELD)?;
                    }
                    continue;
                }
                Step::Ate => {
                    self.draw_food(terminal, &game)?;
                    self.write(terminal, &game, best, HELP)?;
                    continue;
                }
                Step::Won => "You won! Enter plays again, Q quits",
                Step::Crashed => "Game over. Enter plays again, Q quits",
            };
            self.write(terminal, &game, best, end)?;
            loop {
                match terminal.read()? {
                    Key::ENTER => return Ok(Ok(game.score())),
                    key if quits(key) => return Ok(Err(Quit)),
                    _ => {}
                }
            }
        }
    }

    fn draw_all(&self, terminal: &mut Terminal, game: &Game<WIDTH, HEIGHT>) -> Result<(), Error> {
        terminal.clear()?;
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
        terminal.fill(wall, WALL)?;
        terminal.fill(field, FIELD)?;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let at = Point { x, y };
                if game.is_snake(at) {
                    self.draw(terminal, at, BODY)?;
                }
            }
        }
        self.draw(terminal, game.head(), HEAD)?;
        self.draw_food(terminal, game)
    }

    fn draw_food(&self, terminal: &mut Terminal, game: &Game<WIDTH, HEIGHT>) -> Result<(), Error> {
        match game.food() {
            Some(food) => self.draw(terminal, food, FOOD),
            None => Ok(()),
        }
    }

    fn draw(&self, terminal: &mut Terminal, at: Point, color: Color) -> Result<(), Error> {
        let square = Rectangle {
            left: self.left + at.x as u32 * self.cell + GAP,
            top: ABOVE + at.y as u32 * self.cell + GAP,
            width: self.cell - 2 * GAP,
            height: self.cell - 2 * GAP,
        };
        terminal.fill(square, color)
    }

    /// Writes the line above the field.
    fn write(
        &self,
        terminal: &mut Terminal,
        game: &Game<WIDTH, HEIGHT>,
        best: usize,
        text: &str,
    ) -> Result<(), Error> {
        terminal.move_cursor(self.left.div_ceil(CHARACTER.0), TEXT_ROW)?;
        let score = game.score();
        let best = best.max(score);
        // The spaces cover what was there before.
        let line = line!("Score: {score:<5} Best: {best:<5} {text:<40}");
        terminal.print(line.as_str())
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
