//! What each monster can become, and from which level.

use std::collections::HashMap;

use crate::Result;
use crate::growth;
use crate::monsters::{Kind, Store};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Evolution {
    /// What it becomes, of the same kind.
    pub id: u32,
    /// The level it needs.
    pub level: u32,
}

/// The levels Pokémon need that evolve in some other way, such as with a
/// stone or by trading: those that never evolved before, and the others.
const USUAL_LEVELS: [u32; 2] = [20, 36];

/// Finds what a Pokémon becomes in PokeAPI's tables of species and evolutions.
pub fn of_pokemon(id: u32, species: &str, evolutions: &str) -> Result<Vec<Evolution>> {
    let species = columns(species, ["id", "evolves_from_species_id"])?;
    let needed = columns(evolutions, ["evolved_species_id", "minimum_level"])?;
    // Some evolve in several ways, not all of which need a level.
    let mut levels = HashMap::<u32, u32>::new();
    for (id, level) in needed {
        if let (Some(id), Some(level)) = (id, level) {
            let lowest = levels.entry(id).or_insert(level);
            *lowest = level.min(*lowest);
        }
    }
    let evolved_before = species
        .iter()
        .any(|(own, from)| *own == Some(id) && from.is_some());
    let usual = USUAL_LEVELS[usize::from(evolved_before)];
    let into = species.iter().filter(|(_, from)| *from == Some(id));
    let into = into.filter_map(|(into, _)| *into).map(|into| Evolution {
        id: into,
        level: levels.get(&into).copied().unwrap_or(usual),
    });
    Ok(into.collect())
}

/// Two columns of numbers from a table, by their names.
fn columns(csv: &str, names: [&str; 2]) -> Result<Vec<(Option<u32>, Option<u32>)>> {
    let mut lines = csv.lines();
    let header: Vec<_> = lines.next().unwrap_or_default().split(',').collect();
    let find = |name| {
        let place = header.iter().position(|column| *column == name);
        place.ok_or("진화 정보를 읽을 수 없어요")
    };
    let (first, second) = (find(names[0])?, find(names[1])?);
    let read = |line: &str| {
        let number = |place| line.split(',').nth(place)?.parse().ok();
        (number(first), number(second))
    };
    Ok(lines.map(read).collect())
}

/// What the partner can become now, by `Partner::key`, with the level it will
/// have. Fails with an explanation if there is nothing.
pub fn choices(kind: Kind, id: u32) -> Result<HashMap<String, u32>> {
    let all = Store::new()?.evolutions(kind, id)?;
    ready((kind, id), &all, &growth::levels()?)
}

fn ready(
    (kind, id): (Kind, u32),
    all: &[Evolution],
    levels: &HashMap<String, u32>,
) -> Result<HashMap<String, u32>> {
    let lowest = all.iter().map(|e| e.level).min();
    let lowest = lowest.ok_or("더 진화하지 않아요")?;
    let level = levels.get(&kind.key(id)).copied().unwrap_or(1);
    if level < lowest {
        return Err(format!("Lv.{lowest}부터 진화할 수 있어요 (지금 Lv.{level})").into());
    }
    let ready = all.iter().filter(|e| e.level <= level);
    Ok(ready
        .map(|e| {
            let key = kind.key(e.id);
            let own = levels.get(&key).copied().unwrap_or(1);
            (key, level.max(own))
        })
        .collect())
}

/// Whether growing from one level to another made a new evolution possible.
pub fn unlocked((kind, id): (Kind, u32), before: u32, after: u32) -> bool {
    if before == after {
        return false;
    }
    let all = Store::new().and_then(|s| s.evolutions(kind, id));
    all.is_ok_and(|all| all.iter().any(|e| before < e.level && e.level <= after))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPECIES: &str = "id,identifier,generation_id,evolves_from_species_id,x\n\
        1,bulbasaur,1,,1\n2,ivysaur,1,1,1\n3,venusaur,1,2,1\n\
        25,pikachu,1,172,1\n26,raichu,1,25,1\n172,pichu,2,,1\n\
        27,sandshrew,1,,1\n28,sandslash,1,27,1\n133,eevee,1,,1\n134,vaporeon,1,133,1\n\
        135,jolteon,1,133,1\n";
    const EVOLUTIONS: &str = "id,evolved_species_id,trigger,minimum_level,x\n\
        1,2,1,16,\n2,3,1,32,\n3,26,3,,\n4,28,1,22,\n5,28,3,,\n6,134,3,,\n7,135,3,,\n";

    fn pokemon(id: u32) -> Vec<(u32, u32)> {
        let all = of_pokemon(id, SPECIES, EVOLUTIONS).unwrap();
        all.iter().map(|e| (e.id, e.level)).collect()
    }

    #[test]
    fn pokemon_evolve_at_their_own_level() {
        assert_eq!(pokemon(1), [(2, 16)]);
        assert_eq!(pokemon(2), [(3, 32)]);
        assert_eq!(pokemon(3), []);
        assert_eq!(pokemon(27), [(28, 22)], "some need a level only sometimes");
    }

    #[test]
    fn pokemon_without_a_level_get_a_usual_one() {
        assert_eq!(pokemon(133), [(134, 20), (135, 20)]);
        assert_eq!(pokemon(172), [(25, 20)]);
        assert_eq!(pokemon(25), [(26, 36)]);
    }

    #[test]
    fn rejects_unexpected_tables() {
        assert!(of_pokemon(1, "<html>", EVOLUTIONS).is_err());
        assert!(of_pokemon(1, SPECIES, "<html>").is_err());
    }

    const EEVEE: (Kind, u32) = (Kind::Pokemon, 133);

    #[test]
    fn only_evolutions_of_the_reached_level_are_ready() {
        let all = [(134, 20), (135, 20), (136, 30)].map(|(id, level)| Evolution { id, level });
        let levels = |own| HashMap::from([("pokemon-133".into(), own), ("pokemon-135".into(), 50)]);
        let found = ready(EEVEE, &all, &levels(21)).unwrap();
        // One raised before keeps its higher level.
        let expected = [
            ("pokemon-134".to_owned(), 21),
            ("pokemon-135".to_owned(), 50),
        ];
        assert_eq!(found, HashMap::from(expected));
    }

    #[test]
    fn explains_why_nothing_is_ready() {
        let all = [Evolution { id: 134, level: 20 }];
        let error = |all: &[_]| ready(EEVEE, all, &HashMap::new()).unwrap_err().to_string();
        assert!(
            error(&all).contains("Lv.20") && error(&all).contains("Lv.1"),
            "{}",
            error(&all)
        );
        assert!(error(&[]).contains("더 진화하지 않아요"));
    }
}
