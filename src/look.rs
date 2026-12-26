//! How a monster is shown: as text blocks or as a real picture.

use std::rc::Rc;

use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};

use crate::graphics::{Canvas, Support};
use crate::random::Random;
use crate::sprite::{self, Sprite};

/// Largest height and width of a monster in cells.
const SPACE: (u32, u32) = (8, 16);
/// Usual height and width of a cell, for terminals that do not tell.
const USUAL_CELL: (u32, u32) = (20, 10);

#[derive(Clone, PartialEq)]
pub enum Look {
    Text(Sprite),
    Image(Rc<Canvas>),
}

impl Look {
    /// Height and width in cells.
    pub fn cells(&self) -> (u16, u16) {
        match self {
            Look::Text(sprite) => sprite::cells(sprite),
            Look::Image(canvas) => (canvas.rows, canvas.cols),
        }
    }
}

/// Every look needed for walking. All have the same size.
pub struct Frames {
    /// On the ground and hopping.
    left: [Look; 2],
    right: [Look; 2],
}

impl Frames {
    pub fn text(facing_left: Sprite) -> Self {
        let mut facing_right = facing_left.clone();
        facing_right.iter_mut().for_each(|row| row.reverse());
        let hop = |sprite: Sprite| {
            let gap = vec![None; sprite.first().map_or(0, Vec::len)];
            let (mut low, mut high) = (sprite.clone(), sprite);
            low.insert(0, gap.clone());
            high.push(gap);
            [Look::Text(low), Look::Text(high)]
        };
        Frames {
            left: hop(facing_left),
            right: hop(facing_right),
        }
    }

    /// `None` if the terminal cannot show pictures.
    pub fn images(facing_left: &RgbaImage, support: Support) -> Option<Self> {
        let protocol = support.protocol?;
        let cell = support.cell.unwrap_or(USUAL_CELL);
        let left = enlarge(facing_left, cell);
        let right = imageops::flip_horizontal(&left);
        // Other programs number their pictures too, usually from 1.
        let mut id = 1_000_000 + Random::from_clock().below(1_000_000_000) as u32;
        let mut look = |picture: &RgbaImage, hopping| {
            id += 1;
            let canvas = Canvas::new(id, &on_whole_cells(picture, cell, hopping), cell, protocol);
            Some(Look::Image(Rc::new(canvas.ok()?)))
        };
        Some(Frames {
            left: [look(&left, false)?, look(&left, true)?],
            right: [look(&right, false)?, look(&right, true)?],
        })
    }

    pub fn get(&self, facing_left: bool, hopping: bool) -> &Look {
        let side = if facing_left { &self.left } else { &self.right };
        &side[usize::from(hopping)]
    }
}

/// Resizes a picture to fill the space. Pixel art grows only by whole
/// numbers, which keeps every pixel square and sharp.
fn enlarge(picture: &RgbaImage, cell: (u32, u32)) -> RgbaImage {
    let (width, height) = picture.dimensions();
    let (space_height, space_width) = (SPACE.0 * cell.0, SPACE.1 * cell.1);
    let times = (space_width / width).min(space_height / height);
    if times >= 1 {
        return imageops::resize(picture, width * times, height * times, FilterType::Nearest);
    }
    let fits = image::DynamicImage::from(picture.clone());
    fits.resize(space_width, space_height, FilterType::Triangle)
        .into_rgba8()
}

/// Pads a picture to whole cells, with room to hop by half a cell.
fn on_whole_cells(picture: &RgbaImage, cell: (u32, u32), hopping: bool) -> RgbaImage {
    let hop = cell.0 / 2;
    let (width, height) = picture.dimensions();
    let full_width = width.div_ceil(cell.1) * cell.1;
    let full_height = (height + hop).div_ceil(cell.0) * cell.0;
    let mut canvas = RgbaImage::from_pixel(full_width, full_height, Rgba([0; 4]));
    let ground = full_height - height;
    let top = if hopping { ground - hop } else { ground };
    let left = (full_width - width) / 2;
    imageops::replace(&mut canvas, picture, left.into(), top.into());
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::Protocol;

    #[test]
    fn pixel_art_grows_by_whole_numbers() {
        let picture = RgbaImage::from_pixel(39, 46, Rgba([9, 9, 9, 255]));
        assert_eq!(enlarge(&picture, (20, 10)).dimensions(), (39 * 3, 46 * 3));
        assert_eq!(enlarge(&picture, (40, 20)).dimensions(), (39 * 6, 46 * 6));
    }

    #[test]
    fn large_pictures_shrink_to_fit() {
        let picture = RgbaImage::from_pixel(320, 200, Rgba([9, 9, 9, 255]));
        assert_eq!(enlarge(&picture, (20, 10)).dimensions(), (160, 100));
    }

    #[test]
    fn hopping_changes_neither_size_nor_picture() {
        let picture = RgbaImage::from_pixel(33, 47, Rgba([9, 9, 9, 255]));
        let solid = |c: &RgbaImage| c.pixels().filter(|p| p[3] > 0).count();
        let low = on_whole_cells(&picture, (20, 10), false);
        let high = on_whole_cells(&picture, (20, 10), true);
        assert_eq!(low.dimensions(), (40, 60));
        assert_eq!(high.dimensions(), (40, 60));
        assert_eq!((solid(&low), solid(&high)), (33 * 47, 33 * 47));
        assert_ne!(low, high);
    }

    #[test]
    fn every_frame_is_a_different_picture_of_the_same_size() {
        let picture = RgbaImage::from_fn(40, 40, |x, _| Rgba([x as u8, 9, 9, 255]));
        assert!(Frames::images(&picture, Support::default()).is_none());
        let support = Support {
            protocol: Some(Protocol::Kitty),
            cell: None,
        };
        let images = Frames::images(&picture, support).unwrap();
        let text = Frames::text(vec![vec![Some([1, 2, 3]), None]; 3]);
        for f in [images, text] {
            let all = [
                f.get(true, false),
                f.get(true, true),
                f.get(false, false),
                f.get(false, true),
            ];
            for (i, a) in all.iter().enumerate() {
                assert_eq!(a.cells(), all[0].cells());
                assert!(all[..i].iter().all(|b| a != b));
            }
        }
    }
}
