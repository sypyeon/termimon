//! Monster pictures: decoding, shrinking and painting with half-block characters.

use std::collections::BTreeMap;
use std::io::Write;

use image::RgbaImage;

use crate::Result;

pub type Rgb = [u8; 3];
/// Rows of pixels; `None` is transparent.
pub type Sprite = Vec<Vec<Option<Rgb>>>;

/// Longest side of a monster drawn with characters, in pixels. One cell is 1
/// pixel wide and 2 tall. Most icons fit without shrinking, so they stay sharp.
pub const MAX_SIDE: u32 = 32;
/// Samples per side taken from the original for each shrunken pixel.
const SAMPLES: u32 = 8;

/// Decodes an image, dropping its background and empty border.
pub fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    let mut img = image::load_from_memory(bytes)?.to_rgba8();
    if img.pixels().all(|p| p[3] == 255) {
        remove_background(&mut img);
    }
    let bounds = bounds(&img).ok_or("empty picture")?;
    Ok(crop(&img, bounds))
}

/// The leftmost, top, rightmost and bottom visible pixels.
type Bounds = (u32, u32, u32, u32);

pub fn bounds(img: &RgbaImage) -> Option<Bounds> {
    let solid = img.enumerate_pixels().filter(|(_, _, p)| p[3] > 127);
    solid.fold(None, |b, (x, y, _)| {
        let (l, t, r, b) = b.unwrap_or((x, y, x, y));
        Some((l.min(x), t.min(y), r.max(x), b.max(y)))
    })
}

pub fn crop(img: &RgbaImage, (left, top, right, bottom): Bounds) -> RgbaImage {
    let (width, height) = (right - left + 1, bottom - top + 1);
    image::imageops::crop_imm(img, left, top, width, height).to_image()
}

/// Turns a picture into pixels to paint, shrunk to `max_side` if larger.
pub fn shrink(img: &RgbaImage, max_side: u32) -> Sprite {
    let (width, height) = img.dimensions();
    let scale = f64::from(width.max(height)) / f64::from(max_side);
    let scale = scale.max(1.0);
    let shrink = |side: u32| ((f64::from(side) / scale).round() as u32).max(1);
    let (out_width, out_height) = (shrink(width), shrink(height));

    let pixel = |x: u32, y: u32| {
        let samples = (0..SAMPLES * SAMPLES).filter_map(|i| {
            let source = |at: u32, sub: u32, from: u32, to: u32| {
                (at * SAMPLES + sub) * from / (to * SAMPLES)
            };
            let sx = source(x, i % SAMPLES, width, out_width);
            let sy = source(y, i / SAMPLES, height, out_height);
            let [r, g, b, a] = img.get_pixel(sx, sy).0;
            (a > 127).then_some([r, g, b])
        });
        let samples: Vec<_> = samples.collect();
        // Slightly below half, so thin tails and whiskers survive.
        let visible = samples.len() as u32 >= SAMPLES * SAMPLES * 2 / 5;
        visible.then(|| main_colour(&samples))
    };
    (0..out_height)
        .map(|y| (0..out_width).map(|x| pixel(x, y)).collect())
        .collect()
}

/// The colour that covers most of an area. Averaging would look blurry.
fn main_colour(samples: &[Rgb]) -> Rgb {
    // Group similar shades, since drawings rarely repeat a colour exactly.
    let mut groups = BTreeMap::<Rgb, Vec<Rgb>>::new();
    for &rgb in samples {
        groups.entry(rgb.map(|c| c / 32)).or_default().push(rgb);
    }
    // Dark outlines count a little less, or they would swallow small monsters.
    // Much less, and black eyes disappear.
    let weight = |group: &Vec<Rgb>| {
        let [r, g, b] = group[0].map(u32::from);
        let dark = 3 * r + 6 * g + b < 600;
        group.len() * if dark { 17 } else { 20 }
    };
    let main = groups.values().max_by_key(|g| weight(g));
    let main = main.expect("an area has at least one sample");
    [0, 1, 2].map(|c| {
        let sum: usize = main.iter().map(|rgb| usize::from(rgb[c])).sum();
        (sum / main.len()) as u8
    })
}

/// Makes white that touches the border transparent, for pictures drawn on a
/// plain background. White inside an outline stays.
fn remove_background(img: &mut RgbaImage) {
    let (width, height) = img.dimensions();
    let sides = (0..height).flat_map(|y| [(0, y), (width - 1, y)]);
    let ends = (0..width).flat_map(|x| [(x, 0), (x, height - 1)]);
    let mut pending: Vec<_> = sides.chain(ends).collect();
    while let Some((x, y)) = pending.pop() {
        let Some(p) = img.get_pixel_mut_checked(x, y) else {
            continue;
        };
        // Not quite pure white, to include soft edges.
        if p[3] == 0 || p.0.iter().any(|&c| c < 235) {
            continue;
        }
        p[3] = 0;
        pending.extend([
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ]);
    }
}

/// Height and width in cells. A cell holds two pixels, one above the other.
pub fn cells(sprite: &Sprite) -> (u16, u16) {
    let width = sprite.first().map_or(0, Vec::len);
    (sprite.len().div_ceil(2) as u16, width as u16)
}

/// What the terminal can display.
#[derive(Clone, Copy)]
pub enum Colours {
    /// Any RGB colour.
    Full,
    /// The 256-colour palette, which practically every terminal has.
    Basic,
}

impl Colours {
    pub fn detect() -> Self {
        let full = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit")
            || std::env::var_os("WT_SESSION").is_some();
        if full { Colours::Full } else { Colours::Basic }
    }

    fn code(self, rgb: Rgb) -> String {
        match self {
            Colours::Full => format!("2;{};{};{}", rgb[0], rgb[1], rgb[2]),
            Colours::Basic => format!("5;{}", nearest_256(rgb)),
        }
    }
}

/// Paints at a (row, column) cell. Leaves the cursor and colours changed.
pub fn paint(sprite: &Sprite, (row, col): (u16, u16), colours: Colours, out: &mut Vec<u8>) {
    for (r, pair) in sprite.chunks(2).enumerate() {
        for (c, &top) in pair[0].iter().enumerate() {
            let bottom = pair.get(1).and_then(|below| below[c]);
            let (glyph, fg, bg) = match (top, bottom) {
                (None, None) => continue,
                (Some(t), b) => ('▀', t, b),
                (None, Some(b)) => ('▄', b, None),
            };
            move_to(row + r as u16, col + c as u16, out);
            push(out, format_args!("\x1b[0;38;{}m", colours.code(fg)));
            if let Some(bg) = bg {
                push(out, format_args!("\x1b[48;{}m", colours.code(bg)));
            }
            push(out, format_args!("{glyph}"));
        }
    }
}

pub fn move_to(row: u16, col: u16, out: &mut Vec<u8>) {
    push(out, format_args!("\x1b[{};{}H", row + 1, col + 1));
}

pub fn push(out: &mut Vec<u8>, text: std::fmt::Arguments) {
    out.write_fmt(text).expect("writing to memory cannot fail");
}

/// Closest entry of the 256-colour palette, skipping the first 16 because
/// users change those with themes.
fn nearest_256(rgb: Rgb) -> u8 {
    let cube = |i: u8| if i == 0 { 0 } else { 55 + 40 * i };
    (16..=255u8)
        .min_by_key(|&i| {
            let candidate = match i {
                16..=231 => [(i - 16) / 36, (i - 16) / 6 % 6, (i - 16) % 6].map(cube),
                _ => [8 + 10 * (i - 232); 3],
            };
            (0..3)
                .map(|c| u32::from(rgb[c].abs_diff(candidate[c])).pow(2))
                .sum::<u32>()
        })
        .expect("the range is not empty")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn from_image(bytes: &[u8], max_side: u32) -> Result<Sprite> {
        Ok(shrink(&decode(bytes)?, max_side))
    }

    fn png(img: &RgbaImage) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(vec![]);
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn crops_transparent_edges() {
        let mut img = RgbaImage::new(30, 30);
        img.put_pixel(10, 12, Rgba([1, 2, 3, 255]));
        img.put_pixel(12, 12, Rgba([4, 5, 6, 255]));
        let s = from_image(&png(&img), 16).unwrap();
        assert_eq!(s, vec![vec![Some([1, 2, 3]), None, Some([4, 5, 6])]]);
    }

    #[test]
    fn shrinks_to_fit_keeping_proportions_and_colour() {
        let img = RgbaImage::from_pixel(64, 32, Rgba([200, 100, 50, 255]));
        let s = from_image(&png(&img), 16).unwrap();
        assert_eq!((s.len(), s[0].len()), (8, 16));
        assert!(s.iter().flatten().all(|p| *p == Some([200, 100, 50])));
    }

    #[test]
    fn never_mixes_colours() {
        let (red, blue) = ([220, 30, 30], [30, 30, 220]);
        let img = RgbaImage::from_fn(50, 50, |x, y| {
            let [r, g, b] = if (x / 7 + y / 5) % 2 == 0 { red } else { blue };
            Rgba([r, g, b, 255])
        });
        let s = from_image(&png(&img), 16).unwrap();
        assert!(
            s.iter()
                .flatten()
                .flatten()
                .all(|p| [red, blue].contains(p)),
            "{s:?}"
        );
    }

    #[test]
    fn dark_outlines_do_not_swallow_the_body() {
        // Each shrunken pixel is as much outline as body.
        let img = RgbaImage::from_fn(80, 80, |x, _| {
            if x % 5 < 2 {
                Rgba([10, 10, 10, 255])
            } else {
                Rgba([240, 200, 60, 255])
            }
        });
        let s = from_image(&png(&img), 16).unwrap();
        assert!(s.iter().flatten().all(|p| *p == Some([240, 200, 60])));
    }

    #[test]
    fn transparent_neighbours_do_not_darken_the_edge() {
        let mut img = RgbaImage::new(32, 32);
        for (x, _, p) in img.enumerate_pixels_mut() {
            // Odd boundary, so one shrunken pixel is part transparent.
            if x < 15 {
                *p = Rgba([250, 250, 250, 255]);
            }
        }
        img.put_pixel(31, 31, Rgba([250, 250, 250, 255]));
        let s = from_image(&png(&img), 16).unwrap();
        assert!(s.iter().flatten().flatten().all(|p| *p == [250, 250, 250]));
    }

    #[test]
    fn removes_a_white_background_but_not_white_inside() {
        let mut img = RgbaImage::from_pixel(9, 9, Rgba([255, 255, 255, 255]));
        for (x, y) in (2..7).flat_map(|x| (2..7).map(move |y| (x, y))) {
            img.put_pixel(x, y, Rgba([10, 20, 30, 255]));
        }
        img.put_pixel(4, 4, Rgba([255, 255, 255, 255]));
        let s = from_image(&png(&img), 16).unwrap();
        assert_eq!((s.len(), s[0].len()), (5, 5));
        assert_eq!(s[0][0], Some([10, 20, 30]));
        assert_eq!(s[2][2], Some([255, 255, 255]));
    }

    #[test]
    fn keeps_white_edges_of_pictures_with_transparency() {
        let mut img = RgbaImage::from_pixel(3, 1, Rgba([255, 255, 255, 255]));
        img.put_pixel(1, 0, Rgba([0, 0, 0, 0]));
        let s = from_image(&png(&img), 16).unwrap();
        assert_eq!(s, vec![vec![Some([255; 3]), None, Some([255; 3])]]);
    }

    #[test]
    fn rejects_empty_and_broken_images() {
        assert!(from_image(&png(&RgbaImage::new(4, 4)), 16).is_err());
        assert!(from_image(b"<html>not found</html>", 16).is_err());
    }

    #[test]
    fn finds_the_closest_basic_colour() {
        assert_eq!(nearest_256([0, 0, 0]), 16);
        assert_eq!(nearest_256([255, 255, 255]), 231);
        assert_eq!(nearest_256([255, 0, 0]), 196);
        assert_eq!(nearest_256([95, 215, 215]), 80);
        assert_eq!(nearest_256([118, 118, 118]), 243);
    }

    #[test]
    fn paints_in_the_supported_colours() {
        let s = vec![vec![Some([95, 215, 215])]];
        let paint_with = |colours| {
            let mut out = vec![];
            paint(&s, (0, 0), colours, &mut out);
            String::from_utf8(out).unwrap()
        };
        assert!(paint_with(Colours::Full).contains("38;2;95;215;215"));
        assert!(paint_with(Colours::Basic).contains("38;5;80"));
    }
}
