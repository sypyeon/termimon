//! Speech bubbles and menus, drawn in a pixel font that knows Korean.

use std::collections::HashMap;
use std::io::Read;

use flate2::read::GzDecoder;
use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};

use crate::Result;

/// Galmuri11, under the SIL Open Font License (see `assets`).
const FONT: &[u8] = include_bytes!("../../assets/Galmuri11.bdf.gz");
const LINE_HEIGHT: u32 = 16;
/// From the top of a line to the bottom of its letters.
const BASELINE: i32 = 12;
const PADDING: u32 = 6;
const PAPER: Rgba<u8> = Rgba([255, 255, 255, 255]);
const INK: Rgba<u8> = Rgba([40, 40, 48, 255]);
const HIGHLIGHT: Rgba<u8> = Rgba([255, 214, 92, 255]);

struct Glyph {
    advance: u32,
    /// Position of the bottom left corner relative to the pen.
    left: i32,
    bottom: i32,
    /// From top to bottom, the leftmost pixel in the highest bit.
    rows: Vec<u32>,
}

pub struct Font(HashMap<char, Glyph>);

impl Font {
    pub fn load() -> Result<Self> {
        let mut text = String::new();
        GzDecoder::new(FONT).read_to_string(&mut text)?;
        let glyphs = text.split("\nSTARTCHAR ").skip(1).filter_map(parse_glyph);
        Ok(Font(glyphs.collect()))
    }

    fn glyphs(&self, text: &str) -> impl Iterator<Item = &Glyph> {
        text.chars()
            .filter_map(|c| self.0.get(&c).or_else(|| self.0.get(&'?')))
    }

    fn width(&self, text: &str) -> u32 {
        self.glyphs(text).map(|g| g.advance).sum()
    }

    /// A box with one text on each line, and possibly one of them highlighted.
    pub fn panel(&self, lines: &[String], highlighted: Option<usize>, scale: u32) -> RgbaImage {
        let widest = lines.iter().map(|l| self.width(l)).max().unwrap_or(0);
        let width = widest + 2 * PADDING;
        let height = lines.len() as u32 * LINE_HEIGHT + 2 * PADDING;
        let mut panel = RgbaImage::from_fn(width, height, |x, y| {
            let (dx, dy) = (x.min(width - 1 - x), y.min(height - 1 - y));
            match dx + dy {
                0 | 1 => Rgba([0; 4]),
                2 => INK,
                _ if dx == 0 || dy == 0 => INK,
                _ if highlighted.is_some() && line_at(y) == highlighted && dx > 1 => HIGHLIGHT,
                _ => PAPER,
            }
        });
        for (line, text) in lines.iter().enumerate() {
            let mut pen = PADDING as i32;
            let base = (PADDING + line as u32 * LINE_HEIGHT) as i32 + BASELINE;
            for glyph in self.glyphs(text) {
                let top = base - glyph.bottom - glyph.rows.len() as i32;
                for (y, row) in (top..).zip(&glyph.rows) {
                    for x in (0..32).filter(|x| row << x >> 31 == 1) {
                        let x = pen + glyph.left + x;
                        if (0..width as i32).contains(&x) && (0..height as i32).contains(&y) {
                            panel.put_pixel(x as u32, y as u32, INK);
                        }
                    }
                }
                pen += glyph.advance as i32;
            }
        }
        imageops::resize(&panel, width * scale, height * scale, FilterType::Nearest)
    }
}

/// Which line of an unscaled panel is at this height.
pub fn line_at(y: u32) -> Option<usize> {
    Some((y.checked_sub(PADDING)? / LINE_HEIGHT) as usize)
}

/// Reads one character of a BDF font.
fn parse_glyph(text: &str) -> Option<(char, Glyph)> {
    let field = |name: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(name))?;
        line.split_whitespace()
            .map(|n| n.parse::<i32>().ok())
            .collect::<Option<Vec<_>>>()
    };
    let code = u32::try_from(*field("ENCODING ")?.first()?).ok()?;
    let advance = u32::try_from(*field("DWIDTH ")?.first()?).ok()?;
    let [_, _, left, bottom] = field("BBX ")?[..] else {
        return None;
    };
    let rows = text.lines().skip_while(|l| *l != "BITMAP").skip(1);
    let rows = rows.take_while(|l| *l != "ENDCHAR").map(|row| {
        let bits = u32::from_str_radix(row, 16).ok()?;
        bits.checked_shl(32 - 4 * row.len() as u32)
    });
    let glyph = Glyph {
        advance,
        left,
        bottom,
        rows: rows.collect::<Option<_>>()?,
    };
    Some((char::from_u32(code)?, glyph))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ink inside the frame, as text.
    fn ink(panel: &RgbaImage) -> usize {
        panel.pixels().filter(|p| **p == INK).count()
    }

    #[test]
    fn knows_every_letter_it_needs() {
        let font = Font::load().unwrap();
        for c in "피카츄 뷁힣 니드런♀♂ Lv.10 +5 EXP (오늘 30/300)! é".chars() {
            assert!(font.0.contains_key(&c), "{c}");
        }
        assert!(font.width("가") > font.width("i"));
        assert_eq!(font.width("\u{10FFFF}"), font.width("?"));
    }

    #[test]
    fn draws_letters_upright() {
        let font = Font::load().unwrap();
        let l = &font.0[&'L'];
        // A stem on the left, and a foot at the bottom.
        let count: Vec<_> = l.rows.iter().map(|r| r.count_ones()).collect();
        let (foot, stem) = count.split_last().unwrap();
        assert!(stem.iter().all(|n| n < foot), "{count:?}");
        assert!(l.rows.iter().all(|r| r >> 31 == 1));
    }

    #[test]
    fn panels_grow_with_their_text() {
        let font = Font::load().unwrap();
        let panel = |lines: &[&str], scale| {
            let lines: Vec<_> = lines.iter().map(|l| l.to_string()).collect();
            font.panel(&lines, None, scale)
        };
        let small = panel(&["가"], 1);
        let large = panel(&["가나다", "라"], 1);
        assert!(large.width() > small.width());
        assert_eq!(large.height(), small.height() + LINE_HEIGHT);
        assert!(ink(&panel(&["가"], 1)) > ink(&panel(&["　"], 1)));
        assert_eq!(panel(&["가"], 3).width(), 3 * small.width());
    }

    #[test]
    fn highlights_the_line_under_the_pointer() {
        let font = Font::load().unwrap();
        let lines = ["하나".to_owned(), "둘".to_owned()];
        let panel = font.panel(&lines, Some(1), 1);
        let yellow = panel
            .enumerate_pixels()
            .filter(|(_, _, p)| **p == HIGHLIGHT);
        let rows: Vec<_> = yellow.map(|(_, y, _)| line_at(y)).collect();
        assert!(!rows.is_empty() && rows.iter().all(|r| *r == Some(1)));
        assert_eq!(line_at(0), None);
    }
}
