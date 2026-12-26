//! Moving pictures.

use std::collections::HashMap;
use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, RgbaImage};

use crate::{Result, sprite};

/// For frames that do not say how long they last.
const USUAL_DELAY: u64 = 100;

pub struct Animation {
    /// Different pictures, all of the same size.
    pub pictures: Vec<RgbaImage>,
    /// Which picture to show, and until which millisecond.
    steps: Vec<(usize, u64)>,
}

impl Animation {
    pub fn still(picture: RgbaImage) -> Self {
        Animation {
            pictures: vec![picture],
            steps: vec![(0, 1)],
        }
    }

    pub fn decode(gif: &[u8]) -> Result<Self> {
        let frames = GifDecoder::new(Cursor::new(gif))?.into_frames();
        let frames = frames.collect_frames()?;
        let bounds = frames.iter().filter_map(|f| sprite::bounds(f.buffer()));
        let bounds = bounds.reduce(|a, b| {
            let (left, top) = (a.0.min(b.0), a.1.min(b.1));
            (left, top, a.2.max(b.2), a.3.max(b.3))
        });
        let bounds = bounds.ok_or("empty animation")?;

        let mut pictures = vec![];
        let mut steps = vec![];
        let mut known = HashMap::new();
        let mut end = 0;
        for frame in frames {
            let (time, parts) = frame.delay().numer_denom_ms();
            let delay = u64::from(time / parts.max(1));
            end += if delay == 0 { USUAL_DELAY } else { delay };
            let picture = sprite::crop(frame.buffer(), bounds);
            // Many frames repeat an earlier one.
            let index = *known.entry(picture).or_insert_with_key(|picture| {
                pictures.push(picture.clone());
                pictures.len() - 1
            });
            steps.push((index, end));
        }
        Ok(Animation { pictures, steps })
    }

    /// Index of the picture to show after this many milliseconds.
    pub fn at(&self, time: u64) -> usize {
        let time = time % self.steps.last().map_or(1, |s| s.1);
        let step = self.steps.partition_point(|&(_, end)| end <= time);
        self.steps[step].0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba};

    /// Dots at these places, each shown for this many milliseconds.
    fn gif(dots: &[(u32, u32, u32)]) -> Vec<u8> {
        let mut bytes = vec![];
        let mut encoder = GifEncoder::new(&mut bytes);
        for &(x, y, delay) in dots {
            let mut picture = RgbaImage::new(20, 20);
            picture.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            let delay = Delay::from_numer_denom_ms(delay, 1);
            let frame = Frame::from_parts(picture, 0, 0, delay);
            encoder.encode_frame(frame).unwrap();
        }
        drop(encoder);
        bytes
    }

    #[test]
    fn plays_in_a_loop_and_keeps_places() {
        let a = Animation::decode(&gif(&[(5, 5, 100), (7, 9, 200), (5, 5, 100)])).unwrap();
        assert_eq!(a.pictures.len(), 2, "the last frame repeats the first");
        assert!(a.pictures.iter().all(|p| p.dimensions() == (3, 5)));
        assert_eq!(a.pictures[1].get_pixel(2, 4)[3], 255);
        let shown: Vec<_> = [0, 99, 100, 299, 300, 399, 400, 500]
            .map(|t| a.at(t))
            .into();
        assert_eq!(shown, [0, 0, 1, 1, 0, 0, 0, 1]);
    }

    #[test]
    fn frames_without_a_delay_still_advance() {
        let a = Animation::decode(&gif(&[(0, 0, 0), (1, 1, 0)])).unwrap();
        assert_eq!((a.at(50), a.at(150)), (0, 1));
    }

    #[test]
    fn rejects_useless_files() {
        assert!(Animation::decode(b"<html>").is_err());
    }

    #[test]
    fn a_still_never_changes() {
        let a = Animation::still(RgbaImage::new(1, 1));
        assert_eq!((a.at(0), a.at(123_456)), (0, 0));
    }
}
