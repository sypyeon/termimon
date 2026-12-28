//! Characters of our own. Unlike the others they come with the program.

use image::{RgbaImage, imageops};

use crate::Result;
use crate::desktop::Animation;
use crate::monsters::{Kind, Monster};
use crate::sprite;

struct Friend {
    id: u32,
    name: &'static str,
    english: &'static str,
    /// Small, for terminals.
    icon: &'static [u8],
    /// Every frame side by side, facing left: standing, then walking.
    frames: &'static [u8],
    standing: u32,
    walking: u32,
}

const ALL: [Friend; 1] = [Friend {
    id: 1,
    name: "치와와",
    english: "Chihuahua",
    icon: include_bytes!("../assets/friends/chihuahua-icon.png"),
    frames: include_bytes!("../assets/friends/chihuahua.png"),
    standing: 6,
    walking: 5,
}];
/// How long a walking frame lasts, in milliseconds.
const STEP: u64 = 110;
/// Standing is this many times slower.
const CALM: usize = 3;

fn find(id: u32) -> Result<&'static Friend> {
    Ok(ALL.iter().find(|f| f.id == id).ok_or("no such friend")?)
}

pub fn list() -> Vec<Monster> {
    let monster = |f: &Friend| Monster::new(Kind::Friend, f.id, f.name, f.english, String::new());
    ALL.iter().map(monster).collect()
}

pub fn icon(id: u32) -> Result<RgbaImage> {
    sprite::decode(find(id)?.icon)
}

pub fn animation(id: u32) -> Result<Animation> {
    let friend = find(id)?;
    let strip = image::load_from_memory(friend.frames)?.into_rgba8();
    let width = strip.width() / (friend.standing + friend.walking);
    let frame = |i| imageops::crop_imm(&strip, i * width, 0, width, strip.height()).to_image();
    let standing = (0..friend.standing).flat_map(|i| std::iter::repeat_n(frame(i), CALM));
    let walking = (0..friend.walking).map(|i| frame(friend.standing + i));
    Animation::new(standing.collect(), walking.collect(), |i| {
        (i as u64 + 1) * STEP
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_friend_has_an_icon_and_moves() {
        for friend in list() {
            let icon = icon(friend.id).unwrap();
            assert!(
                icon.width().max(icon.height()) <= sprite::MAX_SIDE,
                "stays sharp"
            );
            let moving = animation(friend.id).unwrap();
            assert_ne!(moving.at(0, false), moving.at(0, true));
            assert_ne!(moving.at(0, true), moving.at(STEP, true));
            assert!(friend.matches("치와") && friend.matches("chi"));
        }
        assert!(icon(0).is_err() && animation(0).is_err());
    }
}
