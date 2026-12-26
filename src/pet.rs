//! The partner: its picture and how it wanders.

use crate::look::{Frames, Look};
use crate::random::Random;
use crate::sprite::Sprite;

/// Shown until a monster is chosen. Like most monster pictures it faces left.
/// `o` outline, `b` body, `l` light belly, `w`/`k` eye, `r` cheek.
const PLACEHOLDER: [&str; 10] = [
    "   oo  oo   ",
    "  oboooobo  ",
    "  obbbbbbo  ",
    " obbbbbbbbo ",
    " okwbbkwbbo ",
    "orbbbbbrbbbo",
    "obllllbbbbbo",
    "obllllbbbbo ",
    " obbbbbbbo  ",
    "  oo  oo    ",
];
/// Free columns kept between the sprite and the right edge.
const MARGIN: u16 = 1;
const MIN_COLS: u16 = 40;
const MAX_ROAM: u16 = 30;

pub struct Pet {
    frames: Frames,
    /// Distance from the rightmost spot, so resizing keeps it at the right.
    offset: u16,
    going_left: bool,
    /// Ticks left before choosing what to do next.
    remaining: u32,
    walking: bool,
    step: bool,
    random: Random,
}

impl Pet {
    pub fn new(random: Random, frames: Frames) -> Self {
        Pet {
            frames,
            offset: 0,
            going_left: true,
            remaining: 10,
            walking: true,
            step: false,
            random,
        }
    }

    pub fn set_frames(&mut self, frames: Frames) {
        self.frames = frames;
    }

    /// Advances one animation step inside a terminal of the given size.
    pub fn tick(&mut self, cols: u16) {
        let roam = self.roam(cols);
        self.offset = self.offset.min(roam);
        if self.remaining == 0 {
            self.walking = !self.walking;
            self.remaining = 8 + self.random.below(20) as u32;
            if self.walking {
                self.going_left = self.random.below(2) == 0;
            }
        }
        self.remaining -= 1;
        if !self.walking {
            self.step = false;
            return;
        }
        self.step = !self.step;
        if self.offset == 0 {
            self.going_left = true;
        } else if self.offset == roam {
            self.going_left = false;
        }
        if self.going_left {
            self.offset = (self.offset + 1).min(roam);
        } else {
            self.offset -= 1;
        }
    }

    /// Top-left cell (row, column), or `None` when the terminal is too narrow.
    pub fn position(&self, cols: u16) -> Option<(u16, u16)> {
        let space = self.width() + MARGIN;
        (cols >= MIN_COLS.max(2 * space))
            .then(|| (0, cols - space - self.offset.min(self.roam(cols))))
    }

    /// The picture turned the way it walks.
    pub fn look(&self) -> &Look {
        self.frames.get(self.going_left, self.step)
    }

    fn width(&self) -> u16 {
        self.look().cells().1
    }

    /// How far left it may wander: never past the middle of the screen.
    fn roam(&self, cols: u16) -> u16 {
        (cols / 2)
            .saturating_sub(self.width() + MARGIN)
            .min(MAX_ROAM)
    }
}

pub fn placeholder() -> Sprite {
    let colour = |c| match c {
        'o' => Some([0, 95, 135]),
        'b' => Some([95, 215, 215]),
        'l' => Some([255, 255, 215]),
        'w' => Some([255, 255, 255]),
        'k' => Some([0, 0, 0]),
        'r' => Some([255, 135, 175]),
        _ => None,
    };
    PLACEHOLDER
        .iter()
        .map(|row| row.chars().map(colour).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn wanders_inside_the_right_part_of_the_screen() {
        for cols in [40u16, 80, 200] {
            let mut pet = Pet::new(Random::new(1), Frames::text(placeholder()));
            let mut seen = HashSet::new();
            for _ in 0..2000 {
                pet.tick(cols);
                let (row, col) = pet.position(cols).unwrap();
                let width = pet.look().cells().1;
                assert_eq!(row, 0);
                assert!(col >= cols / 2, "col {col} of {cols}");
                assert!(col + width < cols, "col {col} of {cols}");
                seen.insert(col);
            }
            assert!(seen.len() > 5, "barely moved at {cols}: {seen:?}");
        }
    }

    #[test]
    fn moves_at_most_one_cell_per_tick() {
        let mut pet = Pet::new(Random::new(7), Frames::text(placeholder()));
        let mut last = pet.position(80).unwrap().1;
        for _ in 0..500 {
            pet.tick(80);
            let now = pet.position(80).unwrap().1;
            assert!(now.abs_diff(last) <= 1);
            last = now;
        }
    }

    #[test]
    fn hides_when_too_narrow_and_survives_shrinking() {
        let mut pet = Pet::new(Random::new(1), Frames::text(placeholder()));
        for _ in 0..200 {
            pet.tick(200);
        }
        assert_eq!(pet.position(20), None);
        pet.tick(20);
        pet.tick(40);
        let (_, col) = pet.position(40).unwrap();
        assert!(col + (pet.look().cells().1) < 40);
    }

    #[test]
    fn hops_and_turns_while_walking() {
        let mut pet = Pet::new(Random::new(1), Frames::text(placeholder()));
        let mut looks = vec![];
        for _ in 0..500 {
            pet.tick(80);
            if !looks.contains(pet.look()) {
                looks.push(pet.look().clone());
            }
        }
        assert_eq!(looks.len(), 4, "two steps, two directions");
    }

    #[test]
    fn a_new_picture_changes_size_but_stays_on_screen() {
        let mut pet = Pet::new(Random::new(1), Frames::text(placeholder()));
        for _ in 0..40 {
            pet.tick(80);
        }
        pet.set_frames(Frames::text(vec![vec![Some([9, 9, 9]); 24]; 3]));
        let (_, col) = pet.position(80).unwrap();
        assert!((40..80 - 24).contains(&col));
        assert_eq!(pet.look().cells().1, 24);
        assert_eq!(pet.position(45), None);
    }
}
