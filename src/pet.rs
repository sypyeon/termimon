//! The partner: its picture and how it wanders.

use crate::sprite::{Sprite, cells};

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
    picture: Sprite,
    /// Distance from the rightmost spot, so resizing keeps it at the right.
    offset: u16,
    going_left: bool,
    /// Ticks left before choosing what to do next.
    remaining: u32,
    walking: bool,
    step: bool,
    rng: u32,
}

impl Pet {
    pub fn new(seed: u32, picture: Sprite) -> Self {
        Pet {
            picture,
            offset: 0,
            going_left: true,
            remaining: 10,
            walking: true,
            step: false,
            rng: seed.max(1),
        }
    }

    pub fn set_picture(&mut self, picture: Sprite) {
        self.picture = picture;
    }

    /// Advances one animation step inside a terminal of the given size.
    pub fn tick(&mut self, cols: u16) {
        let roam = self.roam(cols);
        self.offset = self.offset.min(roam);
        if self.remaining == 0 {
            self.walking = !self.walking;
            self.remaining = 8 + self.random() % 20;
            if self.walking {
                self.going_left = self.random().is_multiple_of(2);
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

    /// The picture turned the way it walks, hopping by one pixel.
    pub fn sprite(&self) -> Sprite {
        let mut sprite = self.picture.clone();
        if !self.going_left {
            sprite.iter_mut().for_each(|row| row.reverse());
        }
        let gap = vec![None; self.width().into()];
        let at = if self.step { sprite.len() } else { 0 };
        sprite.insert(at, gap);
        sprite
    }

    fn width(&self) -> u16 {
        cells(&self.picture).1
    }

    /// How far left it may wander: never past the middle of the screen.
    fn roam(&self, cols: u16) -> u16 {
        (cols / 2)
            .saturating_sub(self.width() + MARGIN)
            .min(MAX_ROAM)
    }

    /// Xorshift: plenty for deciding when to take a break.
    fn random(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng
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
            let mut pet = Pet::new(1, placeholder());
            let mut seen = HashSet::new();
            for _ in 0..2000 {
                pet.tick(cols);
                let (row, col) = pet.position(cols).unwrap();
                let width = pet.sprite()[0].len() as u16;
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
        let mut pet = Pet::new(7, placeholder());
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
        let mut pet = Pet::new(1, placeholder());
        for _ in 0..200 {
            pet.tick(200);
        }
        assert_eq!(pet.position(20), None);
        pet.tick(20);
        pet.tick(40);
        let (_, col) = pet.position(40).unwrap();
        assert!(col + (pet.sprite()[0].len() as u16) < 40);
    }

    #[test]
    fn sprite_is_rectangular_and_faces_its_direction() {
        let mut pet = Pet::new(1, placeholder());
        let mut pictures = HashSet::new();
        for _ in 0..500 {
            pet.tick(80);
            let s = pet.sprite();
            assert!(s.iter().all(|r| r.len() == s[0].len()));
            pictures.insert(s);
        }
        assert!(pictures.len() >= 4, "two steps, two directions");
    }

    #[test]
    fn a_new_picture_changes_size_but_stays_on_screen() {
        let mut pet = Pet::new(1, placeholder());
        for _ in 0..40 {
            pet.tick(80);
        }
        pet.set_picture(vec![vec![Some([9, 9, 9]); 24]; 3]);
        let (_, col) = pet.position(80).unwrap();
        assert!((40..80 - 24).contains(&col));
        assert_eq!(pet.sprite()[0].len(), 24);
        assert_eq!(pet.position(45), None);
    }
}
