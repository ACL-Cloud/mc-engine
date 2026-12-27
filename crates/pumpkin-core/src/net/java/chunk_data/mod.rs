pub mod level_chunk;
pub mod light;
pub mod util;

pub use level_chunk::CChunkData;
pub use light::ChunkLightExt;

use pumpkin_world::biome::cached_chunk_resolver::block_biomes;
use pumpkin_world::chunk::ChunkData;
use pumpkin_world::chunk::palette::SectionBiomePalette;
use pumpkin_world::level::Level;

#[must_use]
pub fn section_biomes(chunk: &ChunkData, level: &Level) -> Box<[SectionBiomePalette]> {
    block_biomes(chunk, &level.loaded_chunks, level.biome_zoom_seed())
}
