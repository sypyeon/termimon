//! Snake: eat, grow, and do not bite yourself.

use std::collections::VecDeque;
use std::time::Duration;

use crossterm::event::KeyCode;

use super::Game;
use crate::random::Random;
use crate::screen::text;
use crate::sprite::{move_to, push};

/// Board cells. Each is two columns wide, which makes it about square.
const WIDTH: i16 = 26;
const HEIGHT: i16 = 16;
const EXP_PER_FOOD: u64 = 2;
const SLOWEST: Duration = Duration::from_millis(150);
const FASTEST: Duration = Duration::from_millis(70);

type Cell = (i16, i16);

pub struct Snake {
    /// Head first.
    body: VecDeque<Cell>,
    direction: Cell,
    /// Turns pressed but not made yet, so quick double turns work.
    turns: VecDeque<Cell>,
    food: Cell,
    eaten: u64,
    crashed: bool,
    waited: Duration,
    random: Random,
}

impl Snake {
    pub fn new(random: Random) -> Self {
        let (x, y) = (WIDTH / 2, HEIGHT / 2);
        let mut snake = Snake {
            body: VecDeque::from([(x, y), (x - 1, y), (x - 2, y)]),
            direction: (1, 0),
            turns: VecDeque::new(),
            food: (0, 0),
            eaten: 0,
            crashed: false,
            waited: Duration::ZERO,
            random,
        };
        snake.place_food();
        snake
    }

    fn step(&mut self) {
        if let Some(turn) = self.turns.pop_front() {
            self.direction = turn;
        }
        let (x, y) = self.body[0];
        let head = (x + self.direction.0, y + self.direction.1);
        let ate = head == self.food;
        if !ate {
            // Moved first: following right behind the tail is allowed.
            self.body.pop_back();
        }
        let inside = (0..WIDTH).contains(&head.0) && (0..HEIGHT).contains(&head.1);
        if !inside || self.body.contains(&head) {
            self.crashed = true;
            return;
        }
        self.body.push_front(head);
        if ate {
            self.eaten += 1;
            self.place_food();
        }
    }

    fn place_food(&mut self) {
        let free: Vec<Cell> = (0..HEIGHT)
            .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
            .filter(|cell| !self.body.contains(cell))
            .collect();
        match free.len() {
            0 => self.crashed = true,
            n => self.food = free[self.random.below(n)],
        }
    }

    /// Time per step, getting shorter with every bite.
    fn pace(&self) -> Duration {
        let faster = Duration::from_millis(3 * self.eaten);
        SLOWEST.saturating_sub(faster).max(FASTEST)
    }
}

impl Game for Snake {
    fn key(&mut self, key: KeyCode) {
        let turn = match key {
            KeyCode::Up | KeyCode::Char('w' | 'k') => (0, -1),
            KeyCode::Down | KeyCode::Char('s' | 'j') => (0, 1),
            KeyCode::Left | KeyCode::Char('a' | 'h') => (-1, 0),
            KeyCode::Right | KeyCode::Char('d' | 'l') => (1, 0),
            _ => return,
        };
        let current = *self.turns.back().unwrap_or(&self.direction);
        let sideways = (turn.0 == 0) != (current.0 == 0);
        if sideways && self.turns.len() < 2 {
            self.turns.push_back(turn);
        }
    }

    fn advance(&mut self, elapsed: Duration) {
        self.waited += elapsed;
        while !self.crashed && self.waited >= self.pace() {
            self.waited -= self.pace();
            self.step();
        }
    }

    fn over(&self) -> bool {
        self.crashed
    }

    fn exp(&self) -> u64 {
        self.eaten * EXP_PER_FOOD
    }

    fn summary(&self) -> String {
        format!("먹이 {}개", self.eaten)
    }

    fn needs(&self) -> (u16, u16) {
        (HEIGHT as u16 + 4, WIDTH as u16 * 2 + 2)
    }

    fn render(&self, (_, cols): (u16, u16), out: &mut Vec<u8>) {
        let left = (cols - self.needs().1) / 2;
        let inner = WIDTH as usize * 2;
        text(out, (0, left), &format!("뱀  먹이 {}", self.eaten), cols);
        text(out, (1, left), &format!("┌{}┐", "─".repeat(inner)), cols);
        for row in 0..HEIGHT as u16 {
            text(out, (row + 2, left), "│", cols);
            text(out, (row + 2, left + 1 + inner as u16), "│", cols);
        }
        let bottom = HEIGHT as u16 + 2;
        text(
            out,
            (bottom, left),
            &format!("└{}┘", "─".repeat(inner)),
            cols,
        );
        text(
            out,
            (bottom + 1, left),
            "방향키로 움직이기  Esc 그만하기",
            cols,
        );

        let mut cell = |(x, y): Cell, colour: u8| {
            move_to(y as u16 + 2, left + 1 + x as u16 * 2, out);
            push(out, format_args!("\x1b[48;5;{colour}m  \x1b[m"));
        };
        cell(self.food, 203);
        for &part in self.body.iter().skip(1) {
            cell(part, 71);
        }
        cell(self.body[0], 156);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snake() -> Snake {
        let mut s = Snake::new(Random::new(1));
        s.food = (0, 0);
        s
    }

    #[test]
    fn eating_grows_and_earns() {
        let mut s = snake();
        let (x, y) = s.body[0];
        s.food = (x + 1, y);
        s.step();
        assert_eq!((s.body.len(), s.exp()), (4, 2));
        assert!(!s.body.contains(&s.food));
        s.food = (0, 0);
        s.step();
        assert_eq!(s.body.len(), 4);
    }

    #[test]
    fn walls_and_own_body_end_the_game() {
        let mut s = snake();
        s.advance(SLOWEST * WIDTH as u32);
        assert!(s.over());
        let mut s = snake();
        s.body = VecDeque::from([(5, 5), (4, 5), (4, 6), (5, 6), (6, 6), (7, 6)]);
        s.key(KeyCode::Down);
        s.step();
        assert!(s.over());
    }

    #[test]
    fn may_follow_its_own_tail() {
        let mut s = snake();
        s.body = VecDeque::from([(5, 5), (4, 5), (4, 6), (5, 6)]);
        s.key(KeyCode::Down);
        s.step();
        assert!(!s.over());
    }

    #[test]
    fn cannot_reverse_but_can_turn_twice_quickly() {
        let mut s = snake();
        let (x, y) = s.body[0];
        s.key(KeyCode::Left);
        s.step();
        assert_eq!(s.body[0], (x + 1, y));
        s.key(KeyCode::Up);
        s.key(KeyCode::Left);
        s.step();
        s.step();
        assert_eq!(s.body[0], (x, y - 1));
        assert!(!s.over());
    }

    #[test]
    fn speeds_up_to_a_limit() {
        let mut s = snake();
        assert_eq!(s.pace(), SLOWEST);
        s.eaten = 10;
        assert!(s.pace() < SLOWEST);
        s.eaten = 1000;
        assert_eq!(s.pace(), FASTEST);
    }

    #[test]
    fn moves_with_time() {
        let mut s = snake();
        let x = s.body[0].0;
        s.advance(SLOWEST / 2);
        assert_eq!(s.body[0].0, x);
        s.advance(SLOWEST * 2);
        assert_eq!(s.body[0].0, x + 2);
    }
}
