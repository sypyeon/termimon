//! Which monsters exist, and downloading their names and pictures.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use image::RgbaImage;
use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
use crate::desktop::Animation;
use crate::sprite::{self, Sprite};
use crate::{Result, http};

/// PokeAPI's own data repository: one file with every name, instead of a
/// thousand API calls.
const POKEMON_NAMES: &str = "https://raw.githubusercontent.com/PokeAPI/pokeapi/master/data/v2/csv/pokemon_species_names.csv";
const POKEMON_PICTURES: &str =
    "https://raw.githubusercontent.com/PokeAPI/sprites/master/sprites/pokemon";
/// A page large enough to hold every Digimon.
const DIGIMON_LIST: &str = "https://digi-api.com/api/v1/digimon?pageSize=5000";
const KOREAN: &str = "3";
const ENGLISH: &str = "9";
/// How long to trust a saved list before looking for new monsters.
const LIST_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Pokemon,
    Digimon,
}

impl Kind {
    /// Tells monsters apart across Pokémon and Digimon.
    pub fn key(self, id: u32) -> String {
        format!("{}-{id}", self.folder())
    }

    fn folder(self) -> &'static str {
        match self {
            Kind::Pokemon => "pokemon",
            Kind::Digimon => "digimon",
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
                self.cached(&file, POKEMON_NAMES, Some(LIST_AGE), |bytes| {
                    parse_pokemon(std::str::from_utf8(bytes)?)
                })
            }
            Kind::Digimon => {
                let file = self.folder.join("digimon.json");
                self.cached(&file, DIGIMON_LIST, Some(LIST_AGE), parse_digimon)
            }
        }
    }

    pub fn picture(&self, monster: &Monster) -> Result<Sprite> {
        let file = self.picture_file(monster.kind, monster.id);
        self.cached(&file, &monster.image_url, None, |bytes| {
            sprite::from_image(bytes, sprite::MAX_SIDE)
        })
    }

    /// Like `picture`, but never downloads.
    pub fn saved_picture(&self, kind: Kind, id: u32, max_side: u32) -> Option<Sprite> {
        let bytes = fs::read(self.picture_file(kind, id)).ok()?;
        sprite::from_image(&bytes, max_side).ok()
    }

    /// The original picture in full size, if it was downloaded before.
    pub fn saved_original(&self, kind: Kind, id: u32) -> Option<RgbaImage> {
        sprite::decode(&fs::read(self.picture_file(kind, id)).ok()?).ok()
    }

    /// The moving picture, if there is one for this monster.
    #[cfg(target_os = "linux")]
    pub fn animation(&self, kind: Kind, id: u32) -> Result<Animation> {
        if kind != Kind::Pokemon {
            return Err("no animations of Digimon".into());
        }
        let file = self.picture_file(kind, id).with_extension("gif");
        let url = format!("{POKEMON_PICTURES}/versions/generation-v/black-white/animated/{id}.gif");
        self.cached(&file, &url, None, Animation::decode)
    }

    fn picture_file(&self, kind: Kind, id: u32) -> PathBuf {
        self.folder.join(kind.folder()).join(format!("{id}.png"))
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
            let bytes = self.agent.get(url).call()?.body_mut().read_to_vec()?;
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

fn parse_digimon(json: &[u8]) -> Result<Vec<Monster>> {
    #[derive(Deserialize)]
    struct Page {
        content: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        id: u32,
        name: String,
        image: String,
    }
    let page: Page = serde_json::from_slice(json)?;
    if page.content.is_empty() {
        return Err("디지몬 목록을 읽을 수 없어요".into());
    }
    Ok(page
        .content
        .into_iter()
        .map(|e| Monster::new(Kind::Digimon, e.id, &e.name, "", e.image))
        .collect())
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
            let url = format!("{POKEMON_PICTURES}/{id}.png");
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
        assert!(list[1].image_url.ends_with("/pokemon/25.png"));
    }

    #[test]
    fn rejects_an_unexpected_file() {
        assert!(parse_pokemon("<html>login</html>").is_err());
    }

    #[test]
    fn reads_the_digimon_list() {
        let json = r#"{"content":[{"id":1,"name":"Agumon","href":"h",
            "image":"https://digi-api.com/images/digimon/w/Agumon.png"}],"pageable":{}}"#;
        let list = parse_digimon(json.as_bytes()).unwrap();
        assert_eq!((list[0].id, list[0].name.as_str()), (1, "Agumon"));
        assert_eq!(list[0].kind, Kind::Digimon);
        assert_eq!(
            list[0].image_url,
            "https://digi-api.com/images/digimon/w/Agumon.png"
        );
        assert!(parse_digimon(br#"{"content":[]}"#).is_err());
        assert!(parse_digimon(b"<html>").is_err());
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
