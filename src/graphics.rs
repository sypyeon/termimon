//! Real pictures in terminals that can show them.
//!
//! There are two common ways: the Kitty protocol, where pictures float above
//! the text, and the older Sixel, where they replace the text they cover.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use image::{ImageFormat, RgbaImage};

use crate::Result;
use crate::sprite::push;

/// Overrides what the terminal says: `kitty`, `sixel` or `text`.
const OVERRIDE: &str = "TERMIMON_GRAPHICS";
/// Asks for Kitty pictures, the size of a cell, and general abilities. Every
/// terminal answers the last one, so nothing more is coming after that.
pub const QUESTION: &[u8] = b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[16t\x1b[c";
const PATIENCE: Duration = Duration::from_millis(500);
/// Kitty accepts at most this much picture data at a time.
const CHUNK: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Protocol {
    Kitty,
    Sixel,
}

/// What the terminal can do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Support {
    /// `None` if it only shows text.
    pub protocol: Option<Protocol>,
    /// Height and width of a cell in pixels, if known.
    pub cell: Option<(u32, u32)>,
}

/// Waits for the answers to `QUESTION`. Also returns what the user typed
/// meanwhile, which arrives mixed in. `receive` waits for input for a while.
pub fn listen(mut receive: impl FnMut(Duration) -> Option<Vec<u8>>) -> (Support, Vec<u8>) {
    let deadline = Instant::now() + PATIENCE;
    let mut input = vec![];
    let mut answers = read_answers(&input);
    while !answers.complete {
        let left = deadline.saturating_duration_since(Instant::now());
        let Some(bytes) = receive(left) else { break };
        input.extend(bytes);
        answers = read_answers(&input);
    }
    let mut support = answers.support;
    match std::env::var(OVERRIDE).as_deref() {
        Ok("kitty") => support.protocol = Some(Protocol::Kitty),
        Ok("sixel") => support.protocol = Some(Protocol::Sixel),
        Ok("text") => support.protocol = None,
        _ => {}
    }
    (support, answers.typed)
}

/// Asks the terminal what it can do. Only for screens of our own, before
/// anything else reads the keyboard; keys pressed meanwhile are lost.
#[cfg(unix)]
pub fn ask() -> Support {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::io::Write;

    let mut stdout = std::io::stdout();
    if stdout
        .write_all(QUESTION)
        .and_then(|()| stdout.flush())
        .is_err()
    {
        return Support::default();
    }
    let receive = |wait: Duration| {
        let input = rustix::stdio::stdin();
        let wait = Timespec::try_from(wait).ok()?;
        let ready = poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&wait));
        ready.ok().filter(|&n| n > 0)?;
        let mut bytes = vec![0; 1024];
        let length = rustix::io::read(input, &mut bytes)
            .ok()
            .filter(|&n| n > 0)?;
        bytes.truncate(length);
        Some(bytes)
    };
    listen(receive).0
}

/// The console has no simple way to wait for the answers.
#[cfg(not(unix))]
pub fn ask() -> Support {
    Support::default()
}

/// Takes every picture off the screen, but keeps them in Kitty's memory.
pub fn hide_all(out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b_Ga=d,d=a,q=2\x1b\\");
}

#[derive(Default)]
struct Answers {
    support: Support,
    typed: Vec<u8>,
    complete: bool,
}

fn read_answers(mut input: &[u8]) -> Answers {
    let mut answers = Answers::default();
    while let Some(&first) = input.first() {
        let length = if input.starts_with(b"\x1b_") {
            let end = input.windows(2).position(|w| w == b"\x1b\\");
            let Some(end) = end else { break };
            if input[..end].ends_with(b";OK") {
                answers.support.protocol = Some(Protocol::Kitty);
            }
            end + 2
        } else if input.starts_with(b"\x1b[") {
            let end = input[2..].iter().position(|b| (0x40..=0x7e).contains(b));
            let Some(end) = end.map(|e| e + 2) else { break };
            let body = String::from_utf8_lossy(&input[2..end]);
            let numbers: Vec<_> = body.trim_start_matches('?').split(';').collect();
            match (input[end], &numbers[..]) {
                (b'c', _) if body.starts_with('?') => {
                    answers.complete = true;
                    if answers.support.protocol.is_none() && numbers[1..].contains(&"4") {
                        answers.support.protocol = Some(Protocol::Sixel);
                    }
                }
                (b't', ["6", height, width]) => {
                    let cell = height.parse().ok().zip(width.parse().ok());
                    answers.support.cell = cell.filter(|&(h, w)| h > 0 && w > 0);
                }
                _ => answers.typed.extend_from_slice(&input[..=end]),
            }
            end + 1
        } else {
            answers.typed.push(first);
            1
        };
        input = &input[length..];
    }
    answers
}

/// A picture encoded for the terminal, covering whole cells.
pub struct Canvas {
    pub id: u32,
    pub rows: u16,
    pub cols: u16,
    pub protocol: Protocol,
    data: Vec<u8>,
}

impl PartialEq for Canvas {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Canvas {
    /// `id` must be unique in the terminal.
    pub fn new(id: u32, picture: &RgbaImage, cell: (u32, u32), protocol: Protocol) -> Result<Self> {
        Ok(Canvas {
            id,
            rows: picture.height().div_ceil(cell.0).try_into()?,
            cols: picture.width().div_ceil(cell.1).try_into()?,
            protocol,
            data: match protocol {
                Protocol::Kitty => kitty_upload(id, picture)?,
                Protocol::Sixel => sixel(picture),
            },
        })
    }

    /// Gives Kitty the picture, which it keeps until `forget`. Shows nothing.
    pub fn upload(&self, out: &mut Vec<u8>) {
        if self.protocol == Protocol::Kitty {
            out.extend_from_slice(&self.data);
        }
    }

    /// Shows it at the cursor.
    pub fn show(&self, out: &mut Vec<u8>) {
        match self.protocol {
            Protocol::Kitty => {
                let Canvas { id, rows, cols, .. } = self;
                let place = format_args!("\x1b_Ga=p,i={id},p=1,c={cols},r={rows},C=1,q=2\x1b\\");
                push(out, place);
            }
            Protocol::Sixel => out.extend_from_slice(&self.data),
        }
    }

    /// Takes it off the screen. Sixels go away when text is written over them.
    pub fn hide(&self, out: &mut Vec<u8>) {
        if self.protocol == Protocol::Kitty {
            push(out, format_args!("\x1b_Ga=d,d=i,i={},q=2\x1b\\", self.id));
        }
    }
}

/// Takes an uploaded picture off the screen and out of Kitty's memory.
pub fn forget(id: u32, out: &mut Vec<u8>) {
    push(out, format_args!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\"));
}

fn kitty_upload(id: u32, picture: &RgbaImage) -> Result<Vec<u8>> {
    let mut png = std::io::Cursor::new(vec![]);
    picture.write_to(&mut png, ImageFormat::Png)?;
    let text = BASE64_STANDARD.encode(png.into_inner());
    let chunks: Vec<_> = text.as_bytes().chunks(CHUNK).collect();
    let mut out = vec![];
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i + 1 < chunks.len());
        if i == 0 {
            push(
                &mut out,
                format_args!("\x1b_Ga=t,f=100,i={id},q=2,m={more};"),
            );
        } else {
            push(&mut out, format_args!("\x1b_Gq=2,m={more};"));
        }
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
    Ok(out)
}

/// Encodes bands of six pixel rows, one colour at a time.
fn sixel(picture: &RgbaImage) -> Vec<u8> {
    let (width, height) = picture.dimensions();
    let (palette, drop_bits) = palette(picture);
    let mut out = vec![];
    // The 1 leaves transparent pixels as they are.
    push(&mut out, format_args!("\x1bP0;1;0q\"1;1;{width};{height}"));
    for (rgb, number) in &palette {
        let [r, g, b] = rgb.map(|c| u32::from(c) * 100 / 255);
        push(&mut out, format_args!("#{number};2;{r};{g};{b}"));
    }
    for top in (0..height).step_by(6) {
        let mut lines = BTreeMap::<usize, Vec<u8>>::new();
        for x in 0..width {
            for bit in 0..6.min(height - top) {
                if let Some(rgb) = visible(picture.get_pixel(x, top + bit).0, drop_bits) {
                    let line = lines.entry(palette[&rgb]);
                    let line = line.or_insert_with(|| vec![0; width as usize]);
                    line[x as usize] |= 1 << bit;
                }
            }
        }
        for (number, line) in lines {
            push(&mut out, format_args!("#{number}"));
            for run in line.chunk_by(|a, b| a == b) {
                let glyph = char::from(b'?' + run[0]);
                push(&mut out, format_args!("!{}{glyph}", run.len()));
            }
            out.push(b'$');
        }
        out.push(b'-');
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

/// Numbers every colour, merging similar ones until they fit in 256.
fn palette(picture: &RgbaImage) -> (BTreeMap<[u8; 3], usize>, u32) {
    let mut drop_bits = 0;
    loop {
        let mut colours: Vec<_> = picture
            .pixels()
            .filter_map(|p| visible(p.0, drop_bits))
            .collect();
        colours.sort_unstable();
        colours.dedup();
        if colours.len() <= 256 {
            return (colours.into_iter().zip(0..).collect(), drop_bits);
        }
        drop_bits += 1;
    }
}

fn visible([r, g, b, a]: [u8; 4], drop_bits: u32) -> Option<[u8; 3]> {
    (a > 127).then(|| [r, g, b].map(|c| c >> drop_bits << drop_bits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn understands_different_terminals() {
        type Case = (&'static [u8], Option<Protocol>, Option<(u32, u32)>);
        let cases: [Case; 4] = [
            (
                b"\x1b_Gi=31;OK\x1b\\\x1b[6;36;18t\x1b[?62;c",
                Some(Protocol::Kitty),
                Some((36, 18)),
            ),
            (
                b"\x1b_Gi=31;OK\x1b\\\x1b[?62;4c",
                Some(Protocol::Kitty),
                None,
            ),
            (
                b"\x1b[6;20;10t\x1b[?62;4;22c",
                Some(Protocol::Sixel),
                Some((20, 10)),
            ),
            (b"\x1b[?1;2c", None, None),
        ];
        for (input, protocol, cell) in cases {
            let answers = read_answers(input);
            assert!(answers.complete);
            assert_eq!(answers.support, Support { protocol, cell });
            assert!(answers.typed.is_empty());
        }
        // The first number is the terminal's class, not an ability.
        assert_eq!(read_answers(b"\x1b[?4;6c").support.protocol, None);
    }

    #[test]
    fn keeps_what_was_typed_meanwhile() {
        let answers = read_answers("l\x1b[As\x1b[?62;4c가".as_bytes());
        assert_eq!(answers.typed, "l\x1b[As가".as_bytes());
    }

    #[test]
    fn answers_may_arrive_in_pieces_or_never() {
        let input = b"\x1b_Gi=31;OK\x1b\\\x1b[6;36;18t\x1b[?62;c";
        for end in 0..input.len() {
            let answers = read_answers(&input[..end]);
            assert!(!answers.complete);
            // A lone Esc may also be a key.
            assert!(matches!(&answers.typed[..], b"" | b"\x1b"), "{end}");
        }
        let mut pieces = input.chunks(3);
        let (support, _) = listen(|_| pieces.next().map(<[u8]>::to_vec));
        assert_eq!(support.cell, Some((36, 18)));
        assert_eq!(listen(|_| None).0, Support::default());
    }

    #[test]
    fn encodes_sixels() {
        let mut img = RgbaImage::new(3, 7);
        img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, Rgba([255, 0, 0, 255]));
        img.put_pixel(2, 6, Rgba([0, 0, 255, 255]));
        let text = String::from_utf8(sixel(&img)).unwrap();
        assert_eq!(
            text,
            "\x1bP0;1;0q\"1;1;3;7#0;2;0;0;100#1;2;100;0;0#1!2@!1?$-#0!2?!1@$-\x1b\\"
        );
    }

    #[test]
    fn many_colours_are_reduced() {
        let img = RgbaImage::from_fn(64, 64, |x, y| Rgba([x as u8 * 4, y as u8 * 4, 99, 255]));
        assert!(palette(&img).0.len() <= 256);
    }

    #[test]
    fn large_uploads_are_split() {
        let mut random = crate::random::Random::new(1);
        let img = RgbaImage::from_fn(80, 80, |_, _| {
            Rgba([random.below(256) as u8, random.below(256) as u8, 0, 255])
        });
        let text = String::from_utf8(kitty_upload(7, &img).unwrap()).unwrap();
        let parts: Vec<_> = text.split_terminator("\x1b\\").collect();
        assert!(parts.len() > 2);
        assert!(parts[0].contains("i=7,q=2,m=1;"));
        assert!(parts.last().unwrap().contains("m=0;"));
        assert!(
            parts
                .iter()
                .all(|p| p.split_once(';').unwrap().1.len() <= CHUNK)
        );
    }
}
