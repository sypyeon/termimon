//! Which monsters exist, and downloading their names and pictures.

use std::collections::HashSet;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use image::{ImageFormat, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::desktop::Animation;
use crate::evolution::{self, Evolution};
use crate::friends;
use crate::sprite;
use crate::{Result, http};

/// PokeAPI's own data repository: one file with every name, instead of a
/// thousand API calls.
const POKEMON_TABLES: &str = "https://raw.githubusercontent.com/PokeAPI/pokeapi/master/data/v2/csv";
/// Icons of the newer Pokémon in the same style, at one exact version.
const NEW_ICONS: &str = "https://raw.githubusercontent.com/darknesspwnsu/pokesprite-v2/32ab52ea6b61871da34d9a3c61c7760c65a37af7/pokemon/regular";
/// The last Pokémon with an icon from the seventh generation.
const LAST_OLD_ICON: u32 = 807;
const POKEMON_PICTURES: &str =
    "https://raw.githubusercontent.com/PokeAPI/sprites/master/sprites/pokemon";
/// One exact version of our own copy, so that nobody can change what is
/// downloaded without a new version of this program.
const DIGIMON: &str = "https://raw.githubusercontent.com/sypyeon/digimon-up-sprites/7a14d1a09efd6f0b8352f1e37abac9705e0a4def";
/// Saved lists from other versions are not used.
const DIGIMON_LIST: &str = "digimon-7a14d1a.json";
/// Shadows are black and let the ground shine through.
const DARKEST_SHADOW: u8 = 16;
const KOREAN: &str = "3";
const ENGLISH: &str = "9";
/// How long to trust a saved list before looking for new monsters.
const LIST_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Pokemon,
    Digimon,
    /// Our own, see `friends`.
    Friend,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Pokemon, Kind::Digimon, Kind::Friend];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Pokemon => "포켓몬",
            Kind::Digimon => "디지몬",
            Kind::Friend => "친구",
        }
    }

    /// Tells monsters of different kinds apart.
    pub fn key(self, id: u32) -> String {
        format!("{}-{id}", self.folder())
    }

    fn folder(self) -> &'static str {
        match self {
            Kind::Pokemon => "pokemon",
            Kind::Digimon => "digimon",
            Kind::Friend => "friend",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Monster {
    pub kind: Kind,
    pub id: u32,
    pub name: String,
    image_url: String,
    /// Every name in lower case, for searching.
    names: String,
}

impl Monster {
    pub fn new(kind: Kind, id: u32, name: &str, other_name: &str, image_url: String) -> Self {
        Monster {
            kind,
            id,
            name: name.to_owned(),
            image_url,
            names: format!("{name}\n{other_name}").to_lowercase(),
        }
    }

    pub fn key(&self) -> String {
        self.kind.key(self.id)
    }

    /// Whether a search finds it by part of a name or the start of its number.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        self.names.contains(&query) || self.id.to_string().starts_with(&query)
    }
}

/// An entry of our list of Digimon.
#[derive(Deserialize)]
struct Digimon {
    folder: String,
    name: Names,
    /// Missing if there are no pictures.
    id: Option<u32>,
    frames: Option<Frames>,
    #[serde(default)]
    stage: Stage,
    /// Folders, some with a remark such as `numemon[mistake]`.
    #[serde(default)]
    evolves_to: Vec<String>,
}

#[derive(Default, Deserialize)]
struct Stage {
    en: String,
}

impl Stage {
    /// The level needed to reach it.
    fn level(&self) -> u32 {
        match self.en.as_str() {
            "Baby II" => 5,
            "Rookie" => 10,
            "Champion" | "Armor" => 20,
            "Ultimate" => 35,
            "Mega" => 50,
            "Mega+" => 65,
            _ => 1,
        }
    }
}

#[derive(Deserialize)]
struct Names {
    ko: String,
    en: String,
}

/// How many pictures each animation has.
#[derive(Clone, Copy, Deserialize)]
struct Frames {
    idle: usize,
    walking: usize,
}

/// Downloads monsters, keeping copies so each is fetched only once.
pub struct Store {
    agent: ureq::Agent,
    folder: PathBuf,
}

impl Store {
    pub fn new() -> Result<Self> {
        let folder = dirs::cache_dir().ok_or("홈 폴더를 찾을 수 없어요")?;
        Ok(Store {
            agent: http::agent(),
            folder: folder.join("termimon"),
        })
    }

    pub fn list(&self, kind: Kind) -> Result<Vec<Monster>> {
        match kind {
            Kind::Pokemon => {
                let file = self.folder.join("pokemon.csv");
                let url = format!("{POKEMON_TABLES}/pokemon_species_names.csv");
                self.cached(&file, &url, Some(LIST_AGE), |bytes| {
                    parse_pokemon(std::str::from_utf8(bytes)?)
                })
            }
            Kind::Digimon => {
                let digimon = self.digimon()?.into_iter();
                Ok(digimon.filter_map(|d| d.monster()).collect())
            }
            Kind::Friend => Ok(friends::list()),
        }
    }

    /// What a monster can become.
    pub fn evolutions(&self, kind: Kind, id: u32) -> Result<Vec<Evolution>> {
        match kind {
            Kind::Pokemon => {}
            Kind::Digimon => return Ok(digimon_evolutions(id, &self.digimon()?)),
            Kind::Friend => return Ok(vec![]),
        }
        let table = |name: &str| {
            let file = self.folder.join(format!("{name}.csv"));
            let url = format!("{POKEMON_TABLES}/{name}.csv");
            self.cached(&file, &url, Some(LIST_AGE), |bytes| {
                let text = std::str::from_utf8(bytes)?;
                // Otherwise it is an error page or the like.
                let usable = text.starts_with("id,");
                usable
                    .then(|| text.to_owned())
                    .ok_or("진화 정보를 읽을 수 없어요".into())
            })
        };
        evolution::of_pokemon(id, &table("pokemon_species")?, &table("pokemon_evolution")?)
    }

    /// Also those of earlier versions that are no longer in the list.
    pub fn list_with_former(&self, kind: Kind) -> Result<Vec<Monster>> {
        let mut list = self.list(kind)?;
        if kind == Kind::Digimon
            && let Ok(bytes) = fs::read(self.folder.join("digimon.json"))
            && let Ok(former) = parse_former_digimon(&bytes)
        {
            let known: HashSet<_> = list.iter().map(|m| m.id).collect();
            list.extend(former.into_iter().filter(|m| !known.contains(&m.id)));
        }
        Ok(list)
    }

    fn digimon(&self) -> Result<Vec<Digimon>> {
        let (file, url) = (
            self.folder.join(DIGIMON_LIST),
            format!("{DIGIMON}/digimon.json"),
        );
        self.cached(&file, &url, None, parse_digimon)
    }

    /// The picture for terminals.
    pub fn picture(&self, monster: &Monster) -> Result<RgbaImage> {
        if monster.kind == Kind::Friend {
            return friends::icon(monster.id);
        }
        let file = self.picture_file(monster.kind, monster.id);
        if monster.kind == Kind::Digimon {
            if monster.image_url.is_empty() {
                let saved = self.saved_picture(monster.kind, monster.id);
                return saved.ok_or_else(|| "no picture".into());
            }
            if !file.exists() {
                let bytes = self.download(&monster.image_url)?;
                let picture = digimon_animation(&[bytes], &[])?.pictures.remove(0);
                let mut png = Cursor::new(vec![]);
                picture.write_to(&mut png, ImageFormat::Png)?;
                write_file(&file, png.get_ref())?;
            }
        }
        self.cached(&file, &monster.image_url, None, sprite::decode)
    }

    /// Like `picture`, but never downloads.
    pub fn saved_picture(&self, kind: Kind, id: u32) -> Option<RgbaImage> {
        if kind == Kind::Friend {
            return friends::icon(id).ok();
        }
        let bytes = fs::read(self.picture_file(kind, id))
            // Where earlier versions kept them.
            .or_else(|_| fs::read(self.former_picture_file(kind, id)))
            .ok()?;
        sprite::decode(&bytes).ok()
    }

    /// Downloads the picture of a monster chosen in an earlier version, which
    /// used others. `None` if it is there already.
    pub fn missing_picture(&self, kind: Kind, id: u32) -> Result<Option<RgbaImage>> {
        if kind == Kind::Friend || self.picture_file(kind, id).exists() {
            return Ok(None);
        }
        let list = self.list(kind)?;
        let monster = list.iter().find(|m| m.id == id);
        monster.map(|m| self.picture(m)).transpose()
    }

    /// The larger picture for the desktop, if it was downloaded before.
    pub fn saved_desktop_picture(&self, kind: Kind, id: u32) -> Option<RgbaImage> {
        let large = match kind {
            Kind::Pokemon => fs::read(self.former_picture_file(kind, id)).ok(),
            Kind::Digimon => None,
            Kind::Friend => return Some(friends::animation(id).ok()?.pictures.swap_remove(0)),
        };
        large
            .and_then(|bytes| sprite::decode(&bytes).ok())
            .or_else(|| self.saved_picture(kind, id))
    }

    /// The large moving picture for the desktop, or a still one if there is no
    /// other.
    pub fn animation(&self, kind: Kind, id: u32) -> Result<Animation> {
        match kind {
            Kind::Pokemon => {}
            Kind::Digimon => return self.digimon_animation(id),
            Kind::Friend => return friends::animation(id),
        }
        let still = self.former_picture_file(kind, id);
        let file = still.with_extension("gif");
        let url = format!("{POKEMON_PICTURES}/versions/generation-v/black-white/animated/{id}.gif");
        self.cached(&file, &url, None, Animation::decode)
            .or_else(|_| {
                let url = format!("{POKEMON_PICTURES}/{id}.png");
                let picture = self.cached(&still, &url, None, sprite::decode)?;
                Ok(Animation::still(picture))
            })
    }

    fn former_picture_file(&self, kind: Kind, id: u32) -> PathBuf {
        self.folder.join(kind.folder()).join(format!("{id}.png"))
    }

    fn digimon_animation(&self, id: u32) -> Result<Animation> {
        let digimon = self.digimon()?.into_iter().find(|d| d.id == Some(id));
        let digimon = digimon.ok_or("not in the list")?;
        let frames = digimon.frames.ok_or("no pictures")?;
        let folder = self.picture_file(Kind::Digimon, id).with_extension("");
        let load = |action: &str, count: usize| -> Result<Vec<Vec<u8>>> {
            let frame = |i| {
                let file = folder.join(format!("{action}-{i:03}.png"));
                let url = digimon.frame_url(action, i);
                self.cached(&file, &url, None, |bytes| {
                    image::load_from_memory(bytes)?;
                    Ok(bytes.to_vec())
                })
            };
            (0..count).map(frame).collect()
        };
        digimon_animation(
            &load("idle", frames.idle)?,
            &load("walking", frames.walking)?,
        )
    }

    fn picture_file(&self, kind: Kind, id: u32) -> PathBuf {
        let folder = match kind {
            Kind::Pokemon => "pokemon-icon",
            // Not where earlier versions kept different pictures.
            Kind::Digimon => "digimon-up",
            Kind::Friend => kind.folder(),
        };
        self.folder.join(folder).join(format!("{id}.png"))
    }

    fn download(&self, url: &str) -> Result<Vec<u8>> {
        Ok(self.agent.get(url).call()?.body_mut().read_to_vec()?)
    }

    /// Reads the saved copy, or downloads one if it is missing, broken or
    /// older than `max_age`. An old copy still beats none when offline.
    fn cached<T>(
        &self,
        file: &Path,
        url: &str,
        max_age: Option<Duration>,
        parse: impl Fn(&[u8]) -> Result<T>,
    ) -> Result<T> {
        let saved = || parse(&fs::read(file)?);
        if is_fresh(file, max_age)
            && let Ok(value) = saved()
        {
            return Ok(value);
        }
        let download = || {
            let bytes = self.download(url)?;
            let value = parse(&bytes)?;
            // Not being able to save only means downloading again next time.
            let _ = write_file(file, &bytes);
            Ok(value)
        };
        download().or_else(|e| saved().map_err(|_| e))
    }
}

fn is_fresh(file: &Path, max_age: Option<Duration>) -> bool {
    let Ok(modified) = fs::metadata(file).and_then(|m| m.modified()) else {
        return false;
    };
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default();
    max_age.is_none_or(|max| age < max)
}

/// Replaces a file in one step, so nobody ever reads a half-written one.
pub fn write_file(file: &Path, bytes: &[u8]) -> Result<()> {
    let folder = file.parent().ok_or("file has no folder")?;
    fs::create_dir_all(folder)?;
    let temporary = file.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&temporary, bytes)?;
    Ok(fs::rename(&temporary, file)?)
}

impl Digimon {
    /// `None` if there are no pictures.
    fn monster(&self) -> Option<Monster> {
        self.frames?;
        let (name, english) = (&self.name.ko, &self.name.en);
        let url = self.frame_url("idle", 0);
        Some(Monster::new(Kind::Digimon, self.id?, name, english, url))
    }

    fn frame_url(&self, action: &str, index: usize) -> String {
        format!("{DIGIMON}/baked/{}/{action}/f_{index:03}.png", self.folder)
    }
}

fn parse_digimon(json: &[u8]) -> Result<Vec<Digimon>> {
    let list: Vec<Digimon> = serde_json::from_slice(json)?;
    if list.is_empty() {
        return Err("디지몬 목록을 읽을 수 없어요".into());
    }
    Ok(list)
}

/// Like in the shows, each stage takes much longer than the one before.
fn digimon_evolutions(id: u32, all: &[Digimon]) -> Vec<Evolution> {
    let Some(own) = all.iter().find(|d| d.id == Some(id)) else {
        return vec![];
    };
    let into = own.evolves_to.iter().filter_map(|to| {
        let folder = to.split(['(', '[']).next()?;
        let digimon = all.iter().find(|d| d.folder == folder)?;
        digimon.frames?;
        Some(Evolution {
            id: digimon.id?,
            level: digimon.stage.level().max(own.stage.level() + 5),
        })
    });
    into.collect()
}

/// Turns the frames of a Digimon, which all share one canvas, into pictures
/// like those of Pokémon: facing left and without a shadow.
fn digimon_animation(idle: &[Vec<u8>], walking: &[Vec<u8>]) -> Result<Animation> {
    let frame = |bytes: &[u8]| -> Result<RgbaImage> {
        let mut picture = image::load_from_memory(bytes)?.into_rgba8();
        for pixel in picture.pixels_mut() {
            let [r, g, b, a] = pixel.0;
            if a < 255 && r.max(g).max(b) <= DARKEST_SHADOW {
                pixel.0 = [0; 4];
            }
        }
        Ok(image::imageops::flip_horizontal(&picture))
    };
    let idle = idle.iter().map(|b| frame(b));
    let walking = walking.iter().map(|b| frame(b));
    let (idle, walking) = (
        idle.collect::<Result<_>>()?,
        walking.collect::<Result<_>>()?,
    );
    // Each is shown for 62.5 milliseconds.
    Animation::new(idle, walking, |i| (i as u64 + 1) * 125 / 2)
}

/// Reads the list from Digi-API that earlier versions saved.
fn parse_former_digimon(json: &[u8]) -> Result<Vec<Monster>> {
    #[derive(Deserialize)]
    struct Page {
        content: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        id: u32,
        name: String,
    }
    let page: Page = serde_json::from_slice(json)?;
    Ok(page
        .content
        .into_iter()
        .map(|e| Monster::new(Kind::Digimon, e.id, &e.name, "", String::new()))
        .collect())
}

/// The small icon, made for being shown at this size.
fn icon_url(id: u32, english: &str) -> String {
    if id <= LAST_OLD_ICON {
        return format!("{POKEMON_PICTURES}/versions/generation-vii/icons/{id}.png");
    }
    let mut name = String::new();
    for c in english.to_lowercase().chars() {
        match c {
            'é' => name.push('e'),
            'a'..='z' | '0'..='9' => name.push(c),
            '\'' | '’' => {}
            _ if name.ends_with('-') => {}
            _ => name.push('-'),
        }
    }
    // The only one that is listed by its colours alone.
    if name == "squawkabilly" {
        name += "-green-plumage";
    }
    format!("{NEW_ICONS}/{name}.png")
}

/// Reads `id,language,name,genus` rows, preferring Korean names.
fn parse_pokemon(csv: &str) -> Result<Vec<Monster>> {
    #[derive(Default)]
    struct Names<'a> {
        korean: &'a str,
        english: &'a str,
    }
    let mut all = std::collections::BTreeMap::<u32, Names>::new();
    for line in csv.lines().skip(1) {
        let mut fields = line.split(',');
        let (Some(id), Some(language), Some(name)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(id) = id.parse() else { continue };
        let names = all.entry(id).or_default();
        match language {
            KOREAN => names.korean = name,
            ENGLISH => names.english = name,
            _ => {}
        }
    }
    all.retain(|_, n| !n.korean.is_empty() || !n.english.is_empty());
    if all.is_empty() {
        return Err("포켓몬 목록을 읽을 수 없어요".into());
    }
    Ok(all
        .into_iter()
        .map(|(id, n)| {
            let name = if n.korean.is_empty() {
                n.english
            } else {
                n.korean
            };
            let url = icon_url(id, n.english);
            Monster::new(Kind::Pokemon, id, name, n.english, url)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSV: &str = "pokemon_species_id,local_language_id,name,genus\n\
        25,1,ピカチュウ,x\n25,3,피카츄,쥐포켓몬\n25,9,Pikachu,Mouse Pokémon\n\
        1,3,이상해씨,씨앗포켓몬\n1,9,Bulbasaur,Seed Pokémon\n\
        2000,9,Newmon,New Pokémon\n";

    #[test]
    fn reads_korean_names_in_dex_order() {
        let list = parse_pokemon(CSV).unwrap();
        let brief: Vec<_> = list.iter().map(|m| (m.id, m.name.as_str())).collect();
        assert_eq!(brief, [(1, "이상해씨"), (25, "피카츄"), (2000, "Newmon")]);
        assert!(list[1].image_url.ends_with("/generation-vii/icons/25.png"));
    }

    #[test]
    fn newer_icons_go_by_name() {
        let names = [
            (807, "Zeraora", "icons/807.png"),
            (808, "Meltan", "/meltan.png"),
            (866, "Mr. Rime", "/mr-rime.png"),
            (865, "Sirfetch’d", "/sirfetchd.png"),
            (931, "Squawkabilly", "/squawkabilly-green-plumage.png"),
            (984, "Great Tusk", "/great-tusk.png"),
        ];
        for (id, name, end) in names {
            assert!(icon_url(id, name).ends_with(end), "{}", icon_url(id, name));
        }
    }

    #[test]
    fn rejects_an_unexpected_file() {
        assert!(parse_pokemon("<html>login</html>").is_err());
    }

    #[test]
    fn reads_the_digimon_list() {
        let json = r#"[{"folder":"agumon","id":289,"name":{"ko":"아구몬","en":"Agumon"},
            "stage":{"ko":"성장기","en":"Rookie"},"frames":{"idle":13,"walking":12,"attack":16}},
            {"folder":"tri","name":{"ko":"트리","en":"Tri"}}]"#;
        let list = parse_digimon(json.as_bytes()).unwrap();
        let monsters: Vec<_> = list.iter().filter_map(Digimon::monster).collect();
        assert_eq!(monsters.len(), 1, "only with pictures");
        assert_eq!((monsters[0].id, monsters[0].name.as_str()), (289, "아구몬"));
        assert!(monsters[0].matches("아구") && monsters[0].matches("agu"));
        assert!(
            monsters[0]
                .image_url
                .ends_with("/baked/agumon/idle/f_000.png")
        );
        assert!(parse_digimon(b"[]").is_err());
        assert!(parse_digimon(b"<html>").is_err());
    }

    #[test]
    fn digimon_evolve_by_stage() {
        let one = |folder: &str, id: u32, stage: &str, to: &str| {
            format!(
                r#"{{"folder":"{folder}","id":{id},"name":{{"ko":"","en":""}},"stage":{{"en":"{stage}"}},
                "evolves_to":[{to}],"frames":{{"idle":1,"walking":1}}}}"#
            )
        };
        let hidden = r#"{"folder":"tri","name":{"ko":"","en":""},"stage":{"en":"Rookie"}}"#;
        let json = [
            one("koromon", 1, "Baby II", r#""agumon","tri","gone""#),
            one(
                "agumon",
                2,
                "Rookie",
                r#""greymon","numemon[mistake]","omnimon(+gabumon)[warp]""#,
            ),
            one("greymon", 3, "Champion", ""),
            one("numemon", 4, "Champion", r#""greymon[mode]""#),
            one("omnimon", 5, "Mega+", ""),
            hidden.to_owned(),
        ];
        let all = parse_digimon(format!("[{}]", json.join(",")).as_bytes()).unwrap();
        let of = |id| {
            let found = digimon_evolutions(id, &all).into_iter();
            found.map(|e| (e.id, e.level)).collect::<Vec<_>>()
        };
        assert_eq!(of(1), [(2, 10)], "only into those with pictures");
        assert_eq!(of(2), [(3, 20), (4, 20), (5, 65)]);
        assert_eq!(of(3), []);
        assert_eq!(of(4), [(3, 25)], "even within a stage it takes a little");
        assert_eq!(of(99), [], "not in the list");
    }

    #[test]
    fn former_digimon_stay_in_the_dex() {
        let folder = std::env::temp_dir().join(format!("termimon-former-{}", std::process::id()));
        let store = Store {
            agent: http::agent(),
            folder: folder.clone(),
        };
        let new = r#"[{"folder":"a","id":1,"name":{"ko":"새이름","en":"A"},"frames":{"idle":1,"walking":1}}]"#;
        let old =
            r#"{"content":[{"id":1,"name":"A","image":"i"},{"id":2,"name":"B","image":"i"}]}"#;
        write_file(&folder.join(DIGIMON_LIST), new.as_bytes()).unwrap();
        write_file(&folder.join("digimon.json"), old.as_bytes()).unwrap();
        let mut png = Cursor::new(vec![]);
        let picture = RgbaImage::from_pixel(3, 3, image::Rgba([9, 99, 9, 255]));
        picture.write_to(&mut png, ImageFormat::Png).unwrap();
        write_file(&folder.join("digimon/2.png"), png.get_ref()).unwrap();

        let names = |list: Vec<Monster>| list.into_iter().map(|m| m.name).collect::<Vec<_>>();
        assert_eq!(names(store.list(Kind::Digimon).unwrap()), ["새이름"]);
        let all = store.list_with_former(Kind::Digimon).unwrap();
        assert!(
            store.picture(&all[1]).is_ok(),
            "the old picture still works"
        );
        assert_eq!(names(all), ["새이름", "B"]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn digimon_face_left_without_a_shadow() {
        let frame = |foot: u32| {
            let mut picture = RgbaImage::new(20, 10);
            // The head is on the right.
            picture.put_pixel(12, 2, image::Rgba([200, 0, 0, 255]));
            picture.put_pixel(foot, 6, image::Rgba([0, 0, 0, 255]));
            picture.put_pixel(5, 9, image::Rgba([0, 0, 0, 168]));
            let mut png = Cursor::new(vec![]);
            picture.write_to(&mut png, ImageFormat::Png).unwrap();
            png.into_inner()
        };
        let a = digimon_animation(&[frame(8)], &[frame(8), frame(10)]).unwrap();
        assert!(a.pictures.iter().all(|p| p.dimensions() == (5, 5)));
        assert_eq!(a.pictures[0].get_pixel(0, 0).0, [200, 0, 0, 255]);
        assert_eq!(a.pictures[0].get_pixel(4, 4).0, [0, 0, 0, 255]);
        assert_eq!((a.at(70, false), a.at(0, true), a.at(70, true)), (0, 0, 1));
    }

    #[test]
    fn matches_either_language_or_number() {
        let pikachu = &parse_pokemon(CSV).unwrap()[1];
        for q in ["", "피카", "PIKA", "25", "2", " 피카츄 "] {
            assert!(pikachu.matches(q), "{q:?}");
        }
        for q in ["이상", "5", "raichu"] {
            assert!(!pikachu.matches(q), "{q:?}");
        }
    }
}
