//! The rules of Snake, without a screen or a keyboard.

#![cfg_attr(not(test), no_std)]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    pub fn opposite(self) -> Self {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: usize,
    pub y: usize,
}

/// What a step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The head moved, and the tail left this place.
    Moved(Point),
    /// The snake ate, so it grew, and there is new food.
    Ate,
    /// It ate the last food, and fills the whole field.
    Won,
    /// It ran into the wall or itself. Nothing moved.
    Crashed,
}

const START_LENGTH: usize = 3;

pub struct Game<const WIDTH: usize, const HEIGHT: usize> {
    /// Where the snake is. Each part has the direction to the next one, towards
    /// the head.
    cells: [[Option<Direction>; WIDTH]; HEIGHT],
    head: Point,
    tail: Point,
    length: usize,
    direction: Direction,
    /// Turns to make in the next steps, so that two quick ones both count.
    turns: [Option<Direction>; 2],
    food: Option<Point>,
    random: u64,
}

impl<const WIDTH: usize, const HEIGHT: usize> Game<WIDTH, HEIGHT> {
    /// A snake in the middle that goes right. The same seed always gives the
    /// same food.
    pub fn new(seed: u64) -> Self {
        const { assert!(WIDTH >= 2 * START_LENGTH && HEIGHT > 0) };
        let (x, y) = (WIDTH / 2, HEIGHT / 2);
        let tail = Point {
            x: x + 1 - START_LENGTH,
            y,
        };
        let mut cells = [[None; WIDTH]; HEIGHT];
        cells[y][tail.x..=x].fill(Some(Direction::Right));
        let mut game = Self {
            cells,
            head: Point { x, y },
            tail,
            length: START_LENGTH,
            direction: Direction::Right,
            turns: [None; 2],
            food: None,
            // Spreads similar seeds out. The generator can't start at zero.
            random: seed.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
        };
        game.food = game.place_food();
        game
    }

    pub fn head(&self) -> Point {
        self.head
    }

    pub fn food(&self) -> Option<Point> {
        self.food
    }

    pub fn direction(&self) -> Direction {
        self.direction
    }

    pub fn score(&self) -> usize {
        self.length - START_LENGTH
    }

    pub fn is_snake(&self, at: Point) -> bool {
        self.cells[at.y][at.x].is_some()
    }

    /// Turns the snake, one step after any turn that still waits. It can't turn
    /// around on the spot.
    pub fn turn(&mut self, to: Direction) {
        let last = self.turns[0].unwrap_or(self.direction);
        if to == last || to == last.opposite() {
            return;
        }
        if let Some(free) = self.turns.iter_mut().find(|turn| turn.is_none()) {
            *free = Some(to);
        }
    }

    pub fn step(&mut self) -> Step {
        if let Some(turn) = self.turns[0] {
            self.direction = turn;
            self.turns = [self.turns[1], None];
        }
        let Some(next) = Self::neighbor(self.head, self.direction) else {
            return Step::Crashed;
        };
        let eats = self.food == Some(next);
        // The tail moves out of the way, unless the snake grows.
        if self.is_snake(next) && (next != self.tail || eats) {
            return Step::Crashed;
        }

        let left = self.tail;
        if !eats {
            let part = self.cells[left.y][left.x].take();
            let part = part.expect("the tail is part of the snake");
            self.tail = Self::neighbor(left, part).expect("the next part is on the field");
        }
        self.cells[self.head.y][self.head.x] = Some(self.direction);
        self.cells[next.y][next.x] = Some(self.direction);
        self.head = next;
        if !eats {
            return Step::Moved(left);
        }
        self.length += 1;
        self.food = self.place_food();
        match self.food {
            Some(_) => Step::Ate,
            None => Step::Won,
        }
    }

    fn neighbor(Point { x, y }: Point, direction: Direction) -> Option<Point> {
        let (x, y) = match direction {
            Direction::Up => (x, y.checked_sub(1)?),
            Direction::Down => (x, y + 1),
            Direction::Left => (x.checked_sub(1)?, y),
            Direction::Right => (x + 1, y),
        };
        (x < WIDTH && y < HEIGHT).then_some(Point { x, y })
    }

    /// Picks any free place, if there is one.
    fn place_food(&mut self) -> Option<Point> {
        let free = WIDTH * HEIGHT - self.length;
        if free == 0 {
            return None;
        }
        // Xorshift. Good enough for food.
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        let choice = (self.random >> 32) as usize % free;
        (0..WIDTH * HEIGHT)
            .map(|i| Point {
                x: i % WIDTH,
                y: i / WIDTH,
            })
            .filter(|point| !self.is_snake(*point))
            .nth(choice)
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction::*, *};

    type Small = Game<6, 4>;

    fn at(x: usize, y: usize) -> Point {
        Point { x, y }
    }

    /// Starts at (3, 2), with its tail at (1, 2).
    fn with_food(food: Point) -> Small {
        let mut game = Small::new(1);
        game.food = Some(food);
        game
    }

    #[test]
    fn moves_and_hits_the_wall() {
        let mut game = with_food(at(0, 0));
        assert_eq!(game.step(), Step::Moved(at(1, 2)));
        assert_eq!(game.step(), Step::Moved(at(2, 2)));
        assert_eq!((game.head(), game.score()), (at(5, 2), 0));
        assert_eq!(game.step(), Step::Crashed);
        assert_eq!(game.head(), at(5, 2));
    }

    #[test]
    fn eats_and_grows() {
        let mut game = with_food(at(4, 2));
        assert_eq!(game.step(), Step::Ate);
        assert_eq!(game.score(), 1);
        assert!(game.is_snake(at(1, 2)) && game.is_snake(at(4, 2)));
        assert!(!game.is_snake(game.food().unwrap()));
    }

    #[test]
    fn turns_twice_but_never_around() {
        let mut game = with_food(at(0, 0));
        game.turn(Left);
        game.turn(Right);
        assert_eq!(game.turns, [None; 2]);
        game.turn(Up);
        game.turn(Down);
        game.turn(Left);
        // No room for a third.
        game.turn(Down);
        game.step();
        assert_eq!(game.head(), at(3, 1));
        game.step();
        assert_eq!(game.head(), at(2, 1));
        game.step();
        assert_eq!(game.head(), at(1, 1));
    }

    #[test]
    fn can_follow_its_tail_but_not_bite_itself() {
        // Four long, in a circle of four.
        let mut game = with_food(at(4, 2));
        game.step();
        game.food = Some(at(0, 0));
        for turn in [Up, Left, Down, Right, Up, Left] {
            game.turn(turn);
            assert!(matches!(game.step(), Step::Moved(_)), "{turn:?}");
        }
        // Five long, which is too much.
        let mut game = with_food(at(4, 2));
        game.step();
        game.food = Some(at(5, 2));
        game.step();
        game.food = Some(at(0, 0));
        for turn in [Up, Left] {
            game.turn(turn);
            game.step();
        }
        game.turn(Down);
        assert_eq!(game.step(), Step::Crashed);
    }

    #[test]
    fn wins_when_it_fills_the_field() {
        // Zigzag down through all columns but the first, and back up through that.
        // This visits every place in a circle.
        let mut game = Small::new(7);
        for _ in 0..10_000 {
            let Point { x, y } = game.head();
            game.turn(match (x, y) {
                (0, 0) => Right,
                (0, _) => Up,
                (5, 0 | 2) => Down,
                (_, 0 | 2) => Right,
                (1, 1) => Down,
                _ => Left,
            });
            match game.step() {
                Step::Won => {
                    assert_eq!(game.score(), 6 * 4 - START_LENGTH);
                    assert_eq!(game.food(), None);
                    return;
                }
                Step::Crashed => panic!("at {x}, {y} with {}", game.score()),
                _ => {}
            }
        }
        panic!("never won");
    }

    #[test]
    fn food_depends_on_the_seed() {
        let food = |seed| Game::<32, 20>::new(seed).food().unwrap();
        assert_eq!(food(5), food(5));
        assert!((0..20).any(|seed| food(seed) != food(5)));
    }
}
