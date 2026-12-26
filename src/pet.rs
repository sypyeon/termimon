//! The partner: its picture and how it wanders.

/// Rows of pixels, each a 256-colour index or transparent.
pub type Sprite = Vec<Vec<Option<u8>>>;

/// Placeholder partner until real monsters are loaded. It faces left.
/// `o` outline, `b` body, `l` light belly, `w`/`k` eye, `r` cheek.
const STEP_A: [&str; 10] = [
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
const STEP_B: [&str; 10] = [
    "            ",
    "   oo  oo   ",
    "  oboooobo  ",
    " obbbbbbbbo ",
    " okwbbkwbbo ",
    "orbbbbbrbbbo",
    "obllllbbbbbo",
    "obllllbbbbbo",
    " obbbbbbbbo ",
    "   oo  oo   ",
];
const WIDTH: u16 = 12;
/// Free columns kept between the sprite and the right edge.
const MARGIN: u16 = 1;
const MIN_COLS: u16 = 40;
const MAX_ROAM: u16 = 30;

pub struct Pet {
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
    pub fn new(seed: u32) -> Self {
        Pet {
            offset: 0,
            going_left: true,
            remaining: 10,
            walking: true,
            step: false,
            rng: seed.max(1),
        }
    }

    /// Advances one animation step inside a terminal of the given size.
    pub fn tick(&mut self, cols: u16) {
        let roam = roam(cols);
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
        (cols >= MIN_COLS).then(|| (0, cols - WIDTH - MARGIN - self.offset.min(roam(cols))))
    }

    pub fn sprite(&self) -> Sprite {
        let picture = if self.step { STEP_B } else { STEP_A };
        picture
            .iter()
            .map(|row| {
                let mut row: Vec<_> = row.chars().map(colour).collect();
                if !self.going_left {
                    row.reverse();
                }
                row
            })
            .collect()
    }

    /// Xorshift: plenty for deciding when to take a break.
    fn random(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng
    }
}

/// How far left it may wander: never past the middle of the screen.
fn roam(cols: u16) -> u16 {
    (cols / 2).saturating_sub(WIDTH + MARGIN).min(MAX_ROAM)
}

fn colour(c: char) -> Option<u8> {
    match c {
        'o' => Some(24),
        'b' => Some(80),
        'l' => Some(230),
        'w' => Some(231),
        'k' => Some(16),
        'r' => Some(211),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn wanders_inside_the_right_part_of_the_screen() {
        for cols in [40u16, 80, 200] {
            let mut pet = Pet::new(1);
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
        let mut pet = Pet::new(7);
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
        let mut pet = Pet::new(1);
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
        let mut pet = Pet::new(1);
        let mut pictures = HashSet::new();
        for _ in 0..500 {
            pet.tick(80);
            let s = pet.sprite();
            assert!(s.iter().all(|r| r.len() == s[0].len()));
            pictures.insert(s);
        }
        assert!(pictures.len() >= 4, "two steps, two directions");
    }
}
