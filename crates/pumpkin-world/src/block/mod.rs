use std::collections::HashMap;

use pumpkin_data::{Block, BlockState, BlockStateId, Property};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::generation::structure::template::{BlockStateResolver, PaletteEntry};

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct BlockStateCodec {
    /// Block name
    #[serde(
        deserialize_with = "parse_block_name",
        serialize_with = "block_to_string"
    )]
    pub name: &'static Block,
    /// Key-value pairs of properties
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<HashMap<String, String>>,
}

fn parse_block_name<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<&'static Block, D::Error> {
    let s = String::deserialize(deserializer)?;
    let block =
        Block::from_name(s.as_str()).ok_or(serde::de::Error::custom("Invalid block name"))?;
    Ok(block)
}

fn block_to_string<S: Serializer>(block: &'static Block, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(block.name)
}

impl BlockStateCodec {
    #[must_use]
    pub fn get_state(&self) -> &'static BlockState {
        let state_id = self.get_state_id();
        BlockState::from_id(state_id)
    }

    #[must_use]
    pub const fn get_block(&self) -> &'static Block {
        self.name
    }

    /// Prefer this over `get_state` when the only the state ID is needed
    #[must_use]
    pub fn get_state_id(&self) -> BlockStateId {
        let block = self.name;

        let Some(properties_map) = &self.properties else {
            return block.default_state.id;
        };

        let props_iter = properties_map
            .iter()
            .filter_map(|(k, v)| Property::from_str_pair(k, v))
            .collect::<Vec<Property>>();

        let block_properties = block.from_properties(&props_iter);
        block_properties.to_state_id(block)
    }

    /// Writes a state as vanilla 26.4 does: the name of the block for its default state, else
    /// `id` and every one of its `properties`.
    #[must_use]
    pub fn state_to_nbt(state_id: BlockStateId) -> NbtTag {
        let block = Block::from_state_id(state_id);
        let name = if block.name.contains(':') {
            block.name.to_owned()
        } else {
            format!("minecraft:{}", block.name)
        };
        if state_id == block.default_state.id {
            return NbtTag::String(name.into());
        }
        let mut properties = NbtCompound::new();
        for property in block.property_values(state_id) {
            properties.put_string(property.key_str(), property.value_str().to_string());
        }
        let mut nbt = NbtCompound::new();
        nbt.put_string("id", name);
        nbt.put_compound("properties", properties);
        NbtTag::Compound(nbt)
    }

    /// Reads a state written by [`Self::state_to_nbt`], or by a version older than 26.3 with
    /// `Name` and `Properties`. Unknown blocks give `None`.
    #[must_use]
    pub fn state_from_nbt(nbt: &NbtTag) -> Option<BlockStateId> {
        let entry = match nbt {
            NbtTag::String(name) => PaletteEntry::new(name.to_string()),
            NbtTag::Compound(compound) => PaletteEntry::from_nbt_compound(compound).ok()?,
            _ => return None,
        };
        BlockStateResolver::resolve_simple(&entry).map(|state| state.id)
    }
}

#[cfg(test)]
mod test {
    use pumpkin_data::BlockStateId;

    use crate::chunk::palette::BLOCK_NETWORK_MAX_BITS;

    #[test]
    fn block_state_nbt_matches_vanilla_layout() {
        use super::BlockStateCodec;
        use pumpkin_data::{Block, Property};

        let state = Block::GRASS_BLOCK.default_state.id;
        let nbt = BlockStateCodec::state_to_nbt(state);
        assert_eq!(nbt.extract_string(), Some("minecraft:grass_block"));
        assert_eq!(BlockStateCodec::state_from_nbt(&nbt), Some(state));

        let snowy = Block::GRASS_BLOCK
            .from_properties(&[Property::Snowy(true)])
            .to_state_id(&Block::GRASS_BLOCK);
        let nbt = BlockStateCodec::state_to_nbt(snowy);
        let compound = nbt.extract_compound().unwrap();
        assert_eq!(compound.get_string("id"), Some("minecraft:grass_block"));
        assert_eq!(
            compound
                .get_compound("properties")
                .and_then(|properties| properties.get_string("snowy")),
            Some("true")
        );
        assert_eq!(BlockStateCodec::state_from_nbt(&nbt), Some(snowy));
    }

    #[test]
    fn states_saved_before_the_new_layout_are_read() {
        use super::BlockStateCodec;
        use pumpkin_data::{Block, Property};
        use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};

        let mut properties = NbtCompound::new();
        properties.put_string("snowy", "true".into());
        let mut old = NbtCompound::new();
        old.put_string("Name", "minecraft:grass_block".into());
        old.put_compound("Properties", properties);
        let snowy = Block::GRASS_BLOCK
            .from_properties(&[Property::Snowy(true)])
            .to_state_id(&Block::GRASS_BLOCK);
        assert_eq!(
            BlockStateCodec::state_from_nbt(&NbtTag::Compound(old)),
            Some(snowy)
        );
        assert_eq!(
            BlockStateCodec::state_from_nbt(&NbtTag::String("minecraft:nothing".into())),
            None
        );
    }

    #[test]
    fn proper_network_bits_per_entry() {
        let addressable = 1u32 << BLOCK_NETWORK_MAX_BITS;
        assert!(
            u32::from(BlockStateId::COUNT) <= addressable,
            "We need to update our constants! {} states do not fit in {BLOCK_NETWORK_MAX_BITS} bits",
            BlockStateId::COUNT
        );
    }
}
