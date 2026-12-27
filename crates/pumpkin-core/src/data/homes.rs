use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{LoadJSONConfiguration, SaveJSONConfiguration};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Home {
    pub dimension: String,
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
}

/// The places players saved with `/sethome`.
#[derive(Deserialize, Serialize, Default)]
#[serde(transparent)]
pub struct HomeList {
    homes: HashMap<Uuid, BTreeMap<String, Home>>,
}

impl HomeList {
    #[must_use]
    pub fn get(&self, player: &Uuid, name: &str) -> Option<&Home> {
        self.homes.get(player)?.get(name)
    }

    pub fn names(&self, player: &Uuid) -> impl Iterator<Item = &str> {
        self.homes
            .get(player)
            .into_iter()
            .flat_map(|homes| homes.keys().map(String::as_str))
    }

    /// Adds or moves a home. Returns `false` when a new home would exceed `limit`.
    pub fn set(&mut self, player: Uuid, name: &str, home: Home, limit: usize) -> bool {
        let homes = self.homes.entry(player).or_default();
        if homes.len() >= limit && !homes.contains_key(name) {
            return false;
        }
        homes.insert(name.to_owned(), home);
        true
    }

    pub fn remove(&mut self, player: &Uuid, name: &str) -> bool {
        let Some(homes) = self.homes.get_mut(player) else {
            return false;
        };
        let removed = homes.remove(name).is_some();
        if homes.is_empty() {
            self.homes.remove(player);
        }
        removed
    }
}

impl LoadJSONConfiguration for HomeList {
    fn get_path() -> &'static Path {
        Path::new("homes.json")
    }
    fn validate(&self) {}
}

impl SaveJSONConfiguration for HomeList {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_counts_new_homes_only() {
        let player = Uuid::from_u128(1);
        let home = |x| Home {
            dimension: "minecraft:overworld".into(),
            position: [x, 64.0, 0.0],
            yaw: 0.0,
            pitch: 0.0,
        };
        let mut list = HomeList::default();
        assert!(list.set(player, "a", home(1.0), 1));
        assert!(!list.set(player, "b", home(2.0), 1));
        assert!(list.set(player, "a", home(3.0), 1));
        assert_eq!(list.get(&player, "a"), Some(&home(3.0)));
        assert!(list.remove(&player, "a"));
        assert!(!list.remove(&player, "a"));
        assert_eq!(list.names(&player).count(), 0);
    }
}
