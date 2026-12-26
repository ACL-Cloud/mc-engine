use std::path::Path;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{LoadJSONConfiguration, SaveJSONConfiguration, banlist_serializer::BannedPlayerEntry};

/// The players who may not talk, stored like the banned players.
#[derive(Deserialize, Serialize, Default)]
#[serde(transparent)]
pub struct MutedPlayerList {
    pub muted_players: Vec<BannedPlayerEntry>,
}

impl MutedPlayerList {
    /// The mute of a player, unless it ran out.
    #[must_use]
    pub fn get_entry(&self, player: &Uuid) -> Option<&BannedPlayerEntry> {
        self.muted_players.iter().find(|entry| {
            entry.uuid == *player
                && entry
                    .expires
                    .is_none_or(|expires| expires > OffsetDateTime::now_utc())
        })
    }

    /// Mutes a player, replacing an earlier mute, and drops the ones that ran out.
    pub fn mute(&mut self, entry: BannedPlayerEntry) {
        let now = OffsetDateTime::now_utc();
        self.muted_players.retain(|old| {
            old.uuid != entry.uuid && old.expires.is_none_or(|expires| expires > now)
        });
        self.muted_players.push(entry);
    }

    pub fn unmute(&mut self, player: &Uuid) -> bool {
        let muted = self.get_entry(player).is_some();
        self.muted_players.retain(|entry| entry.uuid != *player);
        muted
    }
}

impl LoadJSONConfiguration for MutedPlayerList {
    fn get_path() -> &'static Path {
        Path::new("muted-players.json")
    }
    fn validate(&self) {}
}

impl SaveJSONConfiguration for MutedPlayerList {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::GameProfile;

    #[test]
    fn a_mute_ends_by_itself_or_by_command() {
        let profile = GameProfile {
            id: Uuid::from_u128(1),
            name: "Bob".into(),
            properties: arc_swap::ArcSwap::default(),
            profile_actions: None,
        };
        let entry = |seconds| {
            let expires = OffsetDateTime::now_utc() + time::Duration::seconds(seconds);
            BannedPlayerEntry::new(&profile, "Server".into(), Some(expires), String::new())
        };
        let mut list = MutedPlayerList::default();
        list.mute(entry(-1));
        assert!(list.get_entry(&profile.id).is_none());
        list.mute(entry(60));
        assert!(list.get_entry(&profile.id).is_some());
        assert_eq!(list.muted_players.len(), 1);
        assert!(list.unmute(&profile.id));
        assert!(!list.unmute(&profile.id));
    }
}
