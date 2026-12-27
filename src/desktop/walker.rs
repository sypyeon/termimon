//! How the pet moves around the desktop.

use crate::random::Random;

/// Pixels walked in each step.
const SPEED: i32 = 2;
/// How much faster it falls after each step.
const GRAVITY: i32 = 3;

/// Pixels from `left` and `top` up to, but not including, `right` and `bottom`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub struct Walker {
    /// Top-left corner.
    at: (i32, i32),
    /// Width and height.
    size: (i32, i32),
    area: Area,
    facing_left: bool,
    walking: bool,
    /// Steps left before choosing what to do next.
    remaining: u32,
    falling_speed: i32,
    held: bool,
    /// Stands still, unless it is falling.
    paused: bool,
    random: Random,
}

impl Walker {
    /// Starts in the bottom right corner.
    pub fn new(random: Random, size: (i32, i32), area: Area) -> Self {
        Walker {
            at: (area.right - size.0, area.bottom - size.1),
            size,
            area,
            facing_left: true,
            walking: true,
            remaining: 90,
            falling_speed: 0,
            held: false,
            paused: false,
            random,
        }
    }

    /// Advances one animation step.
    pub fn tick(&mut self) {
        if self.held {
            return;
        }
        let floor = self.floor();
        if self.at.1 < floor {
            self.falling_speed += GRAVITY;
            self.at.1 = (self.at.1 + self.falling_speed).min(floor);
            return;
        }
        self.falling_speed = 0;
        if self.paused {
            return;
        }
        if self.remaining == 0 {
            self.walking = !self.walking;
            self.remaining = 60 + self.random.below(240) as u32;
            if self.walking {
                self.facing_left = self.random.below(2) == 0;
            }
        }
        self.remaining -= 1;
        if !self.walking {
            return;
        }
        if self.at.0 <= self.area.left {
            self.facing_left = false;
        } else if self.at.0 >= self.rightmost() {
            self.facing_left = true;
        }
        self.at.0 += if self.facing_left { -SPEED } else { SPEED };
        self.stay_inside();
    }

    pub fn grab(&mut self) {
        self.held = true;
    }

    pub fn pause(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn drag_to(&mut self, at: (i32, i32)) {
        self.at = at;
    }

    pub fn release(&mut self) {
        self.held = false;
        self.falling_speed = 0;
        self.stay_inside();
    }

    /// Changes the size, keeping the feet in place.
    pub fn set_size(&mut self, size: (i32, i32)) {
        self.at.0 += (self.size.0 - size.0) / 2;
        self.at.1 += self.size.1 - size.1;
        self.size = size;
        self.stay_inside();
    }

    pub fn set_area(&mut self, area: Area) {
        self.area = area;
        self.stay_inside();
    }

    fn stay_inside(&mut self) {
        if !self.held {
            self.at.0 = self.at.0.min(self.rightmost()).max(self.area.left);
            self.at.1 = self.at.1.min(self.floor()).max(self.area.top);
        }
    }

    fn rightmost(&self) -> i32 {
        self.area.right - self.size.0
    }

    fn floor(&self) -> i32 {
        self.area.bottom - self.size.1
    }

    pub fn at(&self) -> (i32, i32) {
        self.at
    }
    pub fn is_walking(&self) -> bool {
        self.walking && !self.held && !self.paused && self.at.1 >= self.floor()
    }

    pub fn facing_left(&self) -> bool {
        self.facing_left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Area = Area {
        left: 70,
        top: 30,
        right: 1000,
        bottom: 800,
    };

    fn walker(seed: u32) -> Walker {
        Walker::new(Random::new(seed), (100, 120), AREA)
    }

    #[test]
    fn walks_both_ways_on_the_floor_and_rests() {
        let mut w = walker(1);
        assert_eq!(w.at(), (900, 680));
        let (mut left, mut right, mut rested) = (false, false, false);
        for _ in 0..20_000 {
            let before = w.at().0;
            w.tick();
            let (x, y) = w.at();
            assert!((70..=900).contains(&x) && y == 680);
            match x - before {
                0 => rested = true,
                moved => {
                    assert_eq!(moved < 0, w.facing_left());
                    assert!(w.is_walking());
                    left |= moved < 0;
                    right |= moved > 0;
                }
            }
        }
        assert!(left && right && rested);
    }

    #[test]
    fn stays_where_it_is_held_then_falls_to_the_floor() {
        let mut w = walker(1);
        w.grab();
        w.drag_to((300, 100));
        for _ in 0..500 {
            w.tick();
        }
        assert_eq!(w.at(), (300, 100));
        w.release();
        let mut heights = vec![];
        while w.at().1 < 680 {
            w.tick();
            assert_eq!(w.at().0, 300, "falls straight down");
            heights.push(w.at().1);
            assert!(heights.len() < 100);
        }
        assert!(heights.is_sorted());
        w.tick();
        assert_eq!(w.at().1, 680);
    }

    #[test]
    fn stands_still_while_paused() {
        let mut w = walker(1);
        w.pause(true);
        for _ in 0..500 {
            w.tick();
        }
        assert_eq!(w.at(), (900, 680));
        w.pause(false);
        w.tick();
        assert_ne!(w.at(), (900, 680));
    }

    #[test]
    fn cannot_be_dropped_out_of_reach() {
        for target in [(-5000, -5000), (5000, 5000)] {
            let mut w = walker(1);
            w.grab();
            w.drag_to(target);
            w.release();
            for _ in 0..100 {
                w.tick();
            }
            assert!((70..=900).contains(&w.at().0));
            assert_eq!(w.at().1, 680);
        }
    }

    #[test]
    fn keeps_its_feet_on_the_floor_when_sizes_change() {
        let mut w = walker(1);
        w.set_size((50, 60));
        assert_eq!(w.at().1, 740);
        w.set_area(Area {
            right: 600,
            bottom: 500,
            ..AREA
        });
        for _ in 0..100 {
            w.tick();
        }
        assert!(w.at().0 <= 550);
        assert_eq!(w.at().1, 440);
        // Smaller than the pet: must not crash.
        w.set_area(Area {
            right: 80,
            bottom: 40,
            ..AREA
        });
        w.tick();
    }
}
