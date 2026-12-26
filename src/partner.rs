//! The chosen monster, saved so that starting up needs no network.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::monsters::{Kind, write_file};
use crate::sprite::Sprite;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Partner {
    pub kind: Kind,
    pub id: u32,
    pub name: String,
    pub sprite: Sprite,
}

pub fn path() -> Result<PathBuf> {
    Ok(folder()?.join("partner.json"))
}

/// A file that exists while the pet is turned off.
pub fn hidden_path() -> Result<PathBuf> {
    Ok(folder()?.join("pet-off"))
}

pub fn set_hidden(file: &Path, hidden: bool) -> Result<()> {
    if hidden {
        return write_file(file, b"");
    }
    match fs::remove_file(file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

pub fn folder() -> Result<PathBuf> {
    let data = dirs::data_dir().ok_or("홈 폴더를 찾을 수 없어요")?;
    Ok(data.join("termimon"))
}

impl Partner {
    /// Tells monsters apart across Pokémon and Digimon.
    pub fn key(&self) -> String {
        format!("{}-{}", self.kind.folder(), self.id)
    }
}

/// `None` when nothing has been chosen yet or the file is unusable.
pub fn load(file: &Path) -> Option<Partner> {
    let partner: Partner = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    let width = partner.sprite.first()?.len();
    let valid = width > 0 && partner.sprite.iter().all(|row| row.len() == width);
    valid.then_some(partner)
}

pub fn save(file: &Path, partner: &Partner) -> Result<()> {
    write_file(file, &serde_json::to_vec(partner)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("termimon-partner-{}", std::process::id()));
        let file = dir.join("deep").join("partner.json");
        assert!(load(&file).is_none());
        let partner = Partner {
            kind: Kind::Pokemon,
            id: 25,
            name: "피카츄".into(),
            sprite: vec![vec![Some([1, 2, 3]), None]],
        };
        save(&file, &partner).unwrap();
        assert_eq!(load(&file), Some(partner));
        for broken in [
            "",
            "{}",
            r#"{"kind":"Pokemon","id":1,"name":"x","sprite":[]}"#,
            r#"{"kind":"Pokemon","id":1,"name":"x","sprite":[[null],[null,null]]}"#,
        ] {
            std::fs::write(&file, broken).unwrap();
            assert!(load(&file).is_none(), "{broken}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
