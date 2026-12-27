use dashmap::DashMap;
use pumpkin_util::math::{square_f64, vector2::Vector2};
use rustc_hash::FxBuildHasher;

use crate::chunk::ChunkData;
use crate::chunk::palette::SectionBiomePalette;
use crate::generation::biome::corner_offset;
use crate::level::SyncChunk;

const QUART_PER_SECTION: usize = 4;
const MARGIN: i32 = 1;
const SIZE: usize = 6;
const CELLS: usize = 5;

/// Finds the biome of every block of a chunk from its 4x4x4 cells and those around it.
pub struct ChunkBiomeResolver {
    noise_biomes: Box<[u8]>,
    fiddle: Box<[[f64; 3]]>,
    y_size: usize,
    min_quart_x: i32,
    min_quart_y: i32,
    min_quart_z: i32,
}

/// The biomes of every block of `chunk`: the ones it was generated or stored with, else worked
/// out here and kept, unless a neighbour that decides about the borders isn't loaded.
#[must_use]
pub fn block_biomes(
    chunk: &ChunkData,
    loaded_chunks: &DashMap<Vector2<i32>, SyncChunk, FxBuildHasher>,
    biome_zoom_seed: i64,
) -> Box<[SectionBiomePalette]> {
    if let Some(biomes) = chunk.section.per_block_biomes() {
        return biomes;
    }
    let biomes = ChunkBiomeResolver::new(chunk, loaded_chunks, biome_zoom_seed).fill_sections();
    let own_pos = Vector2::new(chunk.x, chunk.z);
    let has_neighbours = (-1..=1)
        .flat_map(|x| (-1..=1).map(move |z| own_pos.add_raw(x, z)))
        .all(|pos| pos == own_pos || loaded_chunks.contains_key(&pos));
    if has_neighbours {
        chunk.section.set_per_block_biomes(&biomes);
    }
    biomes
}

impl ChunkBiomeResolver {
    // Vanilla reads the margin from neighbours that are at least at the noise biome status. A
    // neighbour that isn't loaded here is replaced by the chunk's own edge.
    #[must_use]
    pub fn new(
        chunk: &ChunkData,
        loaded_chunks: &DashMap<Vector2<i32>, SyncChunk, FxBuildHasher>,
        biome_zoom_seed: i64,
    ) -> Self {
        let own_pos = Vector2::new(chunk.x, chunk.z);
        let neighbours: [Option<SyncChunk>; 9] = std::array::from_fn(|index| {
            let pos = own_pos.add_raw(index as i32 / 3 - 1, index as i32 % 3 - 1);
            (pos != own_pos)
                .then(|| loaded_chunks.get(&pos).map(|entry| entry.value().clone()))
                .flatten()
        });
        let min_quart = Vector2::new(chunk.x << 2, chunk.z << 2);
        Self::from_noise_biomes(
            own_pos,
            chunk.section.min_y,
            chunk.section.count,
            biome_zoom_seed,
            |x, y, z| {
                let dx = (x >> 2) - own_pos.x;
                let dz = (z >> 2) - own_pos.y;
                neighbours[((dx + 1) * 3 + dz + 1) as usize]
                    .as_ref()
                    .map_or_else(
                        || {
                            chunk.section.get_noise_biome_quart(
                                x.clamp(min_quart.x, min_quart.x + 3),
                                y,
                                z.clamp(min_quart.y, min_quart.y + 3),
                            )
                        },
                        |neighbour| neighbour.section.get_noise_biome_quart(x, y, z),
                    )
                    .unwrap_or_default()
            },
        )
    }

    /// `biome` gives the biome of a cell by its world coordinates, up to one cell outside the
    /// chunk on every side.
    pub(crate) fn from_noise_biomes(
        chunk: Vector2<i32>,
        min_y: i32,
        section_count: usize,
        biome_zoom_seed: i64,
        biome: impl Fn(i32, i32, i32) -> u8,
    ) -> Self {
        let min_quart_x = (chunk.x << 2) - MARGIN;
        let min_quart_y = (min_y >> 2) - MARGIN;
        let min_quart_z = (chunk.y << 2) - MARGIN;
        let y_size = section_count * QUART_PER_SECTION + 2 * MARGIN as usize;
        let len = SIZE * y_size * SIZE;
        let mut noise_biomes = vec![0u8; len].into_boxed_slice();
        let mut fiddle = vec![[0.0; 3]; len].into_boxed_slice();
        for x in 0..SIZE {
            for z in 0..SIZE {
                let quart_x = min_quart_x + x as i32;
                let quart_z = min_quart_z + z as i32;
                for y in 0..y_size {
                    let index = Self::index(x, y, z, y_size);
                    let quart_y = min_quart_y + y as i32;
                    noise_biomes[index] = biome(quart_x, quart_y, quart_z);
                    fiddle[index] = corner_offset(biome_zoom_seed, quart_x, quart_y, quart_z);
                }
            }
        }

        Self {
            noise_biomes,
            fiddle,
            y_size,
            min_quart_x,
            min_quart_y,
            min_quart_z,
        }
    }

    #[must_use]
    pub fn fill_sections(&self) -> Box<[SectionBiomePalette]> {
        let sections = (self.y_size - 2 * MARGIN as usize) / QUART_PER_SECTION;
        (0..sections)
            .map(|index| self.fill_section(index))
            .collect()
    }

    #[must_use]
    pub fn fill_section(&self, section_index: usize) -> SectionBiomePalette {
        let min_quart_y_in_section = section_index * QUART_PER_SECTION + MARGIN as usize;
        let noise_biome = self.noise_biome(1, min_quart_y_in_section, 1);
        if !self.has_several_possible_biomes(min_quart_y_in_section, noise_biome) {
            return SectionBiomePalette::Homogeneous(noise_biome);
        }

        let min_quart_y_below_section = min_quart_y_in_section - 1;
        let mut uniform_cells = [None; CELLS * CELLS * CELLS];
        for quart_x in 0..CELLS {
            for quart_y in 0..CELLS {
                for quart_z in 0..CELLS {
                    uniform_cells[(quart_x * CELLS + quart_y) * CELLS + quart_z] =
                        self.uniform_cell(quart_x, min_quart_y_below_section + quart_y, quart_z);
                }
            }
        }

        let min_x = (self.min_quart_x + MARGIN) << 2;
        let min_y = ((self.min_quart_y + MARGIN) << 2) + (section_index as i32) * 16;
        let min_z = (self.min_quart_z + MARGIN) << 2;
        // Block b of an axis lies in interpolation cell (b + 2) / 4, see
        // getInterpolationCellStart/End.
        SectionBiomePalette::from_fn(|x, y, z| {
            let cell = (((x + 2) >> 2) * CELLS + ((y + 2) >> 2)) * CELLS + ((z + 2) >> 2);
            uniform_cells[cell].unwrap_or_else(|| {
                self.get_biome(min_x + x as i32, min_y + y as i32, min_z + z as i32)
            })
        })
    }

    fn has_several_possible_biomes(&self, min_quart_y_in_section: usize, first: u8) -> bool {
        (0..SIZE).any(|x| {
            (0..SIZE).any(|z| {
                (0..SIZE).any(|y| self.noise_biome(x, min_quart_y_in_section + y - 1, z) != first)
            })
        })
    }

    fn uniform_cell(&self, quart_x: usize, quart_y: usize, quart_z: usize) -> Option<u8> {
        let first = self.noise_biome(quart_x, quart_y, quart_z);
        let uniform = (0..8).all(|corner| {
            self.noise_biome(
                quart_x + ((corner >> 2) & 1),
                quart_y + ((corner >> 1) & 1),
                quart_z + (corner & 1),
            ) == first
        });
        uniform.then_some(first)
    }

    fn get_biome(&self, x: i32, y: i32, z: i32) -> u8 {
        let abs_x = x - 2;
        let abs_y = y - 2;
        let abs_z = z - 2;
        let parent_x = ((abs_x >> 2) - self.min_quart_x) as usize;
        let parent_y = ((abs_y >> 2) - self.min_quart_y) as usize;
        let parent_z = ((abs_z >> 2) - self.min_quart_z) as usize;
        let fract_x = f64::from(abs_x & 3) / 4.0;
        let fract_y = f64::from(abs_y & 3) / 4.0;
        let fract_z = f64::from(abs_z & 3) / 4.0;

        let mut min_i = 0;
        let mut min_fiddled_distance = f64::INFINITY;
        for i in 0..8 {
            let x_even = (i & 4) == 0;
            let y_even = (i & 2) == 0;
            let z_even = (i & 1) == 0;
            let corner = Self::index(
                if x_even { parent_x } else { parent_x + 1 },
                if y_even { parent_y } else { parent_y + 1 },
                if z_even { parent_z } else { parent_z + 1 },
                self.y_size,
            );
            let fiddle = self.fiddle[corner];
            // Summed x, y, z here, unlike BiomeManager's z, y, x.
            let next = square_f64(if x_even { fract_x } else { fract_x - 1.0 } + fiddle[0])
                + square_f64(if y_even { fract_y } else { fract_y - 1.0 } + fiddle[1])
                + square_f64(if z_even { fract_z } else { fract_z - 1.0 } + fiddle[2]);
            if min_fiddled_distance > next {
                min_i = i;
                min_fiddled_distance = next;
            }
        }

        self.noise_biome(
            if (min_i & 4) == 0 {
                parent_x
            } else {
                parent_x + 1
            },
            if (min_i & 2) == 0 {
                parent_y
            } else {
                parent_y + 1
            },
            if (min_i & 1) == 0 {
                parent_z
            } else {
                parent_z + 1
            },
        )
    }

    fn noise_biome(&self, quart_x: usize, quart_y: usize, quart_z: usize) -> u8 {
        self.noise_biomes[Self::index(quart_x, quart_y, quart_z, self.y_size)]
    }

    const fn index(quart_x: usize, quart_y: usize, quart_z: usize, y_size: usize) -> usize {
        (quart_x * SIZE + quart_z) * y_size + quart_y
    }
}
