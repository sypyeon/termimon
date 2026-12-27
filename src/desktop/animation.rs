//! Moving pictures.

use std::collections::HashMap;
use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, Frame, RgbaImage};

use crate::{Result, sprite};

/// For frames that do not say how long they last.
const USUAL_DELAY: u64 = 100;

pub struct Animation {
    /// Different pictures, all of the same size.
    pub pictures: Vec<RgbaImage>,
    standing: Steps,
    /// The same as standing if empty.
    walking: Steps,
}

/// Which picture to show, and until which millisecond.
type Steps = Vec<(usize, u64)>;

impl Animation {
    pub fn still(picture: RgbaImage) -> Self {
        Animation {
            pictures: vec![picture],
            standing: vec![(0, 1)],
            walking: vec![],
        }
    }

    pub fn decode(gif: &[u8]) -> Result<Self> {
        let frames = GifDecoder::new(Cursor::new(gif))?.into_frames();
        let frames = frames.collect_frames()?;
        let mut end = 0;
        let ends: Vec<_> = frames
            .iter()
            .map(|frame| {
                let (time, parts) = frame.delay().numer_denom_ms();
                let delay = u64::from(time / parts.max(1));
                end += if delay == 0 { USUAL_DELAY } else { delay };
                end
            })
            .collect();
        let frames = frames.into_iter().map(Frame::into_buffer).collect();
        Animation::new(frames, vec![], |i| ends[i])
    }

    /// From frames on canvases of one size, given when each frame ends.
    pub fn new(
        standing: Vec<RgbaImage>,
        walking: Vec<RgbaImage>,
        end: impl Fn(usize) -> u64,
    ) -> Result<Self> {
        let all = || standing.iter().chain(&walking);
        if standing.is_empty() || all().any(|f| f.dimensions() != standing[0].dimensions()) {
            return Err("unusable animation".into());
        }
        let bounds = all().filter_map(sprite::bounds).reduce(|a, b| {
            let (left, top) = (a.0.min(b.0), a.1.min(b.1));
            (left, top, a.2.max(b.2), a.3.max(b.3))
        });
        let bounds = bounds.ok_or("empty animation")?;

        let mut pictures = vec![];
        let mut known = HashMap::new();
        let mut steps = |frames: &[RgbaImage]| -> Steps {
            let step = |(i, frame): (usize, &RgbaImage)| {
                let picture = sprite::crop(frame, bounds);
                // Many frames repeat an earlier one.
                let index = *known.entry(picture).or_insert_with_key(|picture| {
                    pictures.push(picture.clone());
                    pictures.len() - 1
                });
                (index, end(i))
            };
            frames.iter().enumerate().map(step).collect()
        };
        let (standing, walking) = (steps(&standing), steps(&walking));
        Ok(Animation {
            pictures,
            standing,
            walking,
        })
    }

    /// Index of the picture to show after this many milliseconds.
    pub fn at(&self, time: u64, walking: bool) -> usize {
        let steps = if walking && !self.walking.is_empty() {
            &self.walking
        } else {
            &self.standing
        };
        let time = time % steps.last().map_or(1, |s| s.1);
        let step = steps.partition_point(|&(_, end)| end <= time);
        steps[step].0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Rgba};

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
            .map(|t| a.at(t, false))
            .into();
        assert_eq!(shown, [0, 0, 1, 1, 0, 0, 0, 1]);
    }

    #[test]
    fn frames_without_a_delay_still_advance() {
        let a = Animation::decode(&gif(&[(0, 0, 0), (1, 1, 0)])).unwrap();
        assert_eq!((a.at(50, false), a.at(150, false)), (0, 1));
    }

    #[test]
    fn rejects_useless_files() {
        assert!(Animation::decode(b"<html>").is_err());
    }

    #[test]
    fn a_still_never_changes() {
        let a = Animation::still(RgbaImage::new(1, 1));
        assert_eq!((a.at(0, false), a.at(123_456, false)), (0, 0));
    }
}
