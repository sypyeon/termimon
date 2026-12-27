//! How a monster is shown: as text blocks or as a real picture.

use std::rc::Rc;

use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};

use crate::graphics::{Canvas, Support};
use crate::random::Random;
use crate::sprite::{self, Sprite};

/// Usual height and width of a cell, for terminals that do not tell.
const USUAL_CELL: (u32, u32) = (20, 10);

#[derive(Clone, PartialEq)]
pub enum Look {
    Text(Sprite),
    Image(Rc<Canvas>),
}

impl Look {
    /// A real picture that stands still, in a space of this many rows and
    /// columns. `None` if the terminal cannot show it.
    pub fn picture(
        picture: &RgbaImage,
        space: (u16, u16),
        support: Support,
        id: u32,
    ) -> Option<Self> {
        let cell = support.cell.unwrap_or(USUAL_CELL);
        let space = (u32::from(space.0), u32::from(space.1));
        let picture = fill(picture, (space.1 * cell.1, space.0 * cell.0));
        let canvas = on_whole_cells(&picture, cell, 0, false);
        let canvas = Canvas::new(id, &canvas, cell, support.protocol?);
        Some(Look::Image(Rc::new(canvas.ok()?)))
    }

    /// Height and width in cells.
    pub fn cells(&self) -> (u16, u16) {
        match self {
            Look::Text(sprite) => sprite::cells(sprite),
            Look::Image(canvas) => (canvas.rows, canvas.cols),
        }
    }
}

/// A number to start counting pictures from.
pub fn first_id() -> u32 {
    1_000_000 + Random::from_clock().below(1_000_000_000) as u32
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

    /// Pictures of at most this height and width in cells. `None` if the
    /// terminal cannot show them.
    pub fn images(facing_left: &RgbaImage, space: (u32, u32), support: Support) -> Option<Self> {
        let protocol = support.protocol?;
        let cell = support.cell.unwrap_or(USUAL_CELL);
        let left = fill(facing_left, (space.1 * cell.1, space.0 * cell.0));
        let right = imageops::flip_horizontal(&left);
        // Other programs number their pictures too, usually from 1.
        let mut id = first_id();
        let mut look = |picture: &RgbaImage, hopping| {
            id += 1;
            let canvas = Canvas::new(
                id,
                &on_whole_cells(picture, cell, cell.0 / 2, hopping),
                cell,
                protocol,
            );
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

/// Resizes a picture to fill a space of this width and height. Pixel art
/// grows only by whole numbers, which keeps every pixel square and sharp.
pub fn fill(picture: &RgbaImage, space: (u32, u32)) -> RgbaImage {
    let (width, height) = picture.dimensions();
    let times = (space.0 / width).min(space.1 / height);
    if times >= 1 {
        return imageops::resize(picture, width * times, height * times, FilterType::Nearest);
    }
    let fits = image::DynamicImage::from(picture.clone());
    fits.resize(space.0, space.1, FilterType::Triangle)
        .into_rgba8()
}

/// Pads a picture to whole cells, with room to hop this high.
fn on_whole_cells(picture: &RgbaImage, cell: (u32, u32), hop: u32, hopping: bool) -> RgbaImage {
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
        assert_eq!(fill(&picture, (160, 160)).dimensions(), (39 * 3, 46 * 3));
        assert_eq!(fill(&picture, (320, 320)).dimensions(), (39 * 6, 46 * 6));
    }

    #[test]
    fn large_pictures_shrink_to_fit() {
        let picture = RgbaImage::from_pixel(320, 200, Rgba([9, 9, 9, 255]));
        assert_eq!(fill(&picture, (160, 160)).dimensions(), (160, 100));
    }

    #[test]
    fn hopping_changes_neither_size_nor_picture() {
        let picture = RgbaImage::from_pixel(33, 47, Rgba([9, 9, 9, 255]));
        let solid = |c: &RgbaImage| c.pixels().filter(|p| p[3] > 0).count();
        let low = on_whole_cells(&picture, (20, 10), 10, false);
        let high = on_whole_cells(&picture, (20, 10), 10, true);
        assert_eq!(low.dimensions(), (40, 60));
        assert_eq!(high.dimensions(), (40, 60));
        assert_eq!((solid(&low), solid(&high)), (33 * 47, 33 * 47));
        assert_ne!(low, high);
    }

    #[test]
    fn every_frame_is_a_different_picture_of_the_same_size() {
        let picture = RgbaImage::from_fn(40, 40, |x, _| Rgba([x as u8, 9, 9, 255]));
        assert!(Frames::images(&picture, (8, 16), Support::default()).is_none());
        let support = Support {
            protocol: Some(Protocol::Kitty),
            cell: None,
        };
        let images = Frames::images(&picture, (8, 16), support).unwrap();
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
