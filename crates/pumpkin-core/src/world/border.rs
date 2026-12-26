use pumpkin_nbt::compound::NbtCompound;
use pumpkin_protocol::java::client::play::{
    CInitializeWorldBorder, CSetBorderCenter, CSetBorderLerpSize, CSetBorderSize,
    CSetBorderWarningDelay, CSetBorderWarningDistance,
};
use pumpkin_util::math::boundingbox::BoundingBox;
use pumpkin_util::math::vector3::Vector3;

use crate::entity::Entity;
use crate::net::java::JavaClient;

use super::World;

/// The saved data file of each dimension's border.
pub const SAVE_FILE: &str = "world_border.dat";

/// Vanilla `WorldBorder.MAX_SIZE`.
const MAX_DIAMETER: f64 = 59_999_968.0;
const MAX_CENTER_COORDINATE: i32 = 29_999_984;

pub struct Worldborder {
    pub center_x: f64,
    pub center_z: f64,
    /// The diameter right now.
    pub diameter: f64,
    /// The diameter reached in `lerp_ticks` ticks.
    pub target_diameter: f64,
    pub lerp_ticks: i64,
    pub warning_blocks: i32,
    pub warning_time: i32,
    pub damage_per_block: f64,
    /// How far outside a player may go before taking damage.
    pub safe_zone: f64,
    pub portal_teleport_boundary: i32,
}

impl Default for Worldborder {
    fn default() -> Self {
        Self::new(0.0, 0.0, MAX_DIAMETER)
    }
}

impl Worldborder {
    #[must_use]
    pub const fn new(center_x: f64, center_z: f64, diameter: f64) -> Self {
        Self {
            center_x,
            center_z,
            diameter,
            target_diameter: diameter,
            lerp_ticks: 0,
            warning_blocks: 5,
            warning_time: 300,
            damage_per_block: 0.2,
            safe_zone: 5.0,
            portal_teleport_boundary: MAX_CENTER_COORDINATE,
        }
    }

    /// Reads vanilla's saved border. Missing values keep their default.
    #[must_use]
    pub fn from_save_data(data: &NbtCompound) -> Self {
        let mut border = Self::default();
        for (name, value) in [
            ("center_x", &mut border.center_x),
            ("center_z", &mut border.center_z),
            ("size", &mut border.diameter),
            ("damage_per_block", &mut border.damage_per_block),
            ("safe_zone", &mut border.safe_zone),
        ] {
            if let Some(stored) = data.get_double(name) {
                *value = stored;
            }
        }
        for (name, value) in [
            ("warning_blocks", &mut border.warning_blocks),
            ("warning_time", &mut border.warning_time),
        ] {
            if let Some(stored) = data.get_int(name) {
                *value = stored;
            }
        }
        border.lerp_ticks = data.get_long("lerp_time").unwrap_or(0).max(0);
        border.target_diameter = if border.lerp_ticks > 0 {
            data.get_double("lerp_target").unwrap_or(border.diameter)
        } else {
            border.diameter
        };
        border
    }

    #[must_use]
    pub fn to_save_data(&self) -> NbtCompound {
        let mut data = NbtCompound::new();
        data.put_double("center_x", self.center_x);
        data.put_double("center_z", self.center_z);
        data.put_double("size", self.diameter);
        data.put_double("lerp_target", self.target_diameter);
        data.put_long("lerp_time", self.lerp_ticks);
        data.put_double("damage_per_block", self.damage_per_block);
        data.put_double("safe_zone", self.safe_zone);
        data.put_int("warning_blocks", self.warning_blocks);
        data.put_int("warning_time", self.warning_time);
        data
    }

    /// Moves a border that is growing or shrinking.
    pub fn tick(&mut self) {
        if self.lerp_ticks > 0 {
            self.diameter += (self.target_diameter - self.diameter) / self.lerp_ticks as f64;
            self.lerp_ticks -= 1;
            if self.lerp_ticks == 0 {
                self.diameter = self.target_diameter;
            }
        }
    }

    /// The damage a player at `x`, `z` takes this tick for being outside.
    #[must_use]
    pub fn damage_at(&self, x: f64, z: f64) -> Option<f32> {
        let outside = -(self.distance_to_border(x, z) + self.safe_zone);
        (outside > 0.0 && self.damage_per_block > 0.0)
            .then(|| (outside * self.damage_per_block).floor().max(1.0) as f32)
    }

    fn init_packet(&self) -> CInitializeWorldBorder {
        CInitializeWorldBorder::new(
            self.center_x,
            self.center_z,
            self.diameter,
            self.target_diameter,
            self.lerp_ticks.into(),
            self.portal_teleport_boundary.into(),
            self.warning_blocks.into(),
            self.warning_time.into(),
        )
    }

    pub fn init_client(&self, client: &JavaClient) {
        if let Ok(data) = client.serialize_packet(&self.init_packet()) {
            client.try_enqueue_packet(data);
        }
    }

    pub fn set_center(&mut self, world: &World, x: f64, z: f64) {
        self.center_x = x;
        self.center_z = z;

        world.broadcast_packet_all(&CSetBorderCenter::new(self.center_x, self.center_z));
    }

    /// Changes the diameter at once, or over `ticks`.
    pub fn set_diameter(&mut self, world: &World, diameter: f64, ticks: Option<i64>) {
        self.target_diameter = diameter;
        if let Some(ticks) = ticks {
            self.lerp_ticks = ticks;
            world.broadcast_packet_all(&CSetBorderLerpSize::new(
                self.diameter,
                self.target_diameter,
                ticks.into(),
            ));
        } else {
            self.lerp_ticks = 0;
            self.diameter = diameter;
            world.broadcast_packet_all(&CSetBorderSize::new(self.diameter));
        }
    }

    pub fn add_diameter(&mut self, world: &World, offset: f64, ticks: Option<i64>) {
        self.set_diameter(world, self.diameter + offset, ticks);
    }

    pub fn set_warning_delay(&mut self, world: &World, delay: i32) {
        self.warning_time = delay;

        world.broadcast_packet_all(&CSetBorderWarningDelay::new(self.warning_time.into()));
    }

    pub fn set_warning_distance(&mut self, world: &World, distance: i32) {
        self.warning_blocks = distance;

        world.broadcast_packet_all(&CSetBorderWarningDistance::new(self.warning_blocks.into()));
    }

    pub fn reset(&mut self, world: &World) {
        *self = Self::default();
        world.broadcast_packet_all(&self.init_packet());
    }

    #[must_use]
    pub fn get_distance_to_border(&self, x: f64, z: f64) -> f64 {
        let half = self.diameter / 2.0;
        let from_west = x - (self.center_x - half);
        let from_east = self.center_x + half - x;
        let from_north = z - (self.center_z - half);
        let from_south = self.center_z + half - z;
        from_west.min(from_east).min(from_north).min(from_south)
    }

    /// Pulls `x` and `z` just inside the border.
    #[must_use]
    pub fn clamp_to_bounds(&self, position: Vector3<f64>) -> Vector3<f64> {
        let half = self.diameter / 2.0;
        let inset = f64::from(1.0e-5f32);
        Vector3::new(
            position
                .x
                .clamp(self.center_x - half, self.center_x + half - inset),
            position.y,
            position
                .z
                .clamp(self.center_z - half, self.center_z + half - inset),
        )
    }

    #[must_use]
    pub fn is_within_bounds(&self, x: f64, z: f64, margin: f64) -> bool {
        let half = self.diameter / 2.0;
        x >= self.center_x - half - margin
            && x < self.center_x + half + margin
            && z >= self.center_z - half - margin
            && z < self.center_z + half + margin
    }

    #[must_use]
    pub fn is_inside_close_to_border(&self, entity: &Entity, bounding_box: &BoundingBox) -> bool {
        let size = (bounding_box.max.x - bounding_box.min.x)
            .abs()
            .max((bounding_box.max.z - bounding_box.min.z).abs())
            .max(1.0);
        let pos = entity.pos.load();
        self.get_distance_to_border(pos.x, pos.z) < size * 2.0
            && self.is_within_bounds(pos.x, pos.z, size)
    }

    #[must_use]
    pub fn collision_shape_contains(&self, bounding_box: &BoundingBox) -> bool {
        let half = self.diameter / 2.0;
        let min_x = (self.center_x - half).floor();
        let max_x = (self.center_x + half).ceil();
        let min_z = (self.center_z - half).floor();
        let max_z = (self.center_z + half).ceil();
        bounding_box.min.x >= min_x
            && bounding_box.max.x <= max_x
            && bounding_box.min.z >= min_z
            && bounding_box.max.z <= max_z
    }

    #[must_use]
    pub fn contains(&self, x: f64, z: f64) -> bool {
        self.is_within_bounds(x, z, 0.0)
    }

    #[must_use]
    pub fn distance_to_border(&self, x: f64, z: f64) -> f64 {
        let half = self.diameter / 2.0;
        let from_west = x - (self.center_x - half);
        let from_east = (self.center_x + half) - x;
        let from_north = z - (self.center_z - half);
        let from_south = (self.center_z + half) - z;
        from_west.min(from_east).min(from_north).min(from_south)
    }

    #[must_use]
    pub fn no_border_collision(&self, x: f64, z: f64, bounding_box: &BoundingBox) -> bool {
        let half = self.diameter / 2.0;
        let x_size = bounding_box.max.x - bounding_box.min.x;
        let z_size = bounding_box.max.z - bounding_box.min.z;
        let margin = x_size.abs().max(z_size.abs()).max(1.0);
        let is_inside_close_to_border = self.distance_to_border(x, z) < margin * 2.0
            && x >= self.center_x - half - margin
            && x < self.center_x + half + margin
            && z >= self.center_z - half - margin
            && z < self.center_z + half + margin;
        !is_inside_close_to_border
            || (bounding_box.min.x >= self.center_x - half
                && bounding_box.max.x <= self.center_x + half
                && bounding_box.min.z >= self.center_z - half
                && bounding_box.max.z <= self.center_z + half)
    }

    /// Vanilla `WorldBorder.isWithinBounds(AABB)`: checks half-open `[min, max)` border bounds.
    #[must_use]
    pub fn is_within_bounds_aabb(&self, bounding_box: &BoundingBox) -> bool {
        let inset = f64::from(1.0e-5f32);
        self.is_within_bounds(bounding_box.min.x, bounding_box.min.z, 0.0)
            && self.is_within_bounds(bounding_box.max.x - inset, bounding_box.max.z - inset, 0.0)
    }

    #[must_use]
    pub fn contains_block(&self, x: i32, z: i32) -> bool {
        self.contains(f64::from(x), f64::from(z))
            && self.contains(f64::from(x + 1), f64::from(z + 1))
    }

    #[must_use]
    pub fn contains_chunk(&self, chunk_x: i32, chunk_z: i32) -> bool {
        let min_x = f64::from(chunk_x << 4);
        let min_z = f64::from(chunk_z << 4);
        let max_x = f64::from((chunk_x << 4) + 15);
        let max_z = f64::from((chunk_z << 4) + 15);
        self.contains(min_x, min_z) && self.contains(max_x, max_z)
    }

    #[must_use]
    pub fn clamp_block(&self, x: i32, z: i32) -> (i32, i32) {
        let half = self.diameter / 2.0;
        // A border narrower than one block spans no block boundary, leaving `max`
        // below `min`. `Ord::clamp` panics on an inverted range, so collapse the
        // range onto the single block that holds the centre instead.
        let min_x = (self.center_x - half).floor() as i32;
        let max_x = ((self.center_x + half).floor() as i32 - 1).max(min_x);
        let min_z = (self.center_z - half).floor() as i32;
        let max_z = ((self.center_z + half).floor() as i32 - 1).max(min_z);
        (x.clamp(min_x, max_x), z.clamp(min_z, max_z))
    }

    /// Clamps a position into the border on the horizontal axes.
    #[must_use]
    pub fn clamp_to_bound(&self, x: f64, z: f64) -> (f64, f64) {
        // Unlike `f64::clamp`, an inverted range does not panic.
        let clamp = |value: f64, min: f64, max: f64| if value < min { min } else { value.min(max) };
        let half = self.diameter / 2.0;
        let margin = f64::from(1.0E-5f32);
        (
            clamp(x, self.center_x - half, self.center_x + half - margin),
            clamp(z, self.center_z - half, self.center_z + half - margin),
        )
    }
}

#[cfg(test)]
mod tests {
    use pumpkin_util::math::boundingbox::BoundingBox;
    use pumpkin_util::math::vector3::Vector3;

    use super::Worldborder;

    fn centered_border(diameter: f64) -> Worldborder {
        Worldborder::new(0.0, 0.0, diameter)
    }

    #[test]
    fn a_moving_border_survives_a_restart() {
        let mut border = centered_border(100.0);
        border.target_diameter = 200.0;
        border.lerp_ticks = 100;
        for _ in 0..40 {
            border.tick();
        }
        assert!((border.diameter - 140.0).abs() < 1e-9);

        let mut border = Worldborder::from_save_data(&border.to_save_data());
        assert_eq!(border.lerp_ticks, 60);
        for _ in 0..70 {
            border.tick();
        }
        assert_eq!((border.diameter, border.lerp_ticks), (200.0, 0));
    }

    #[test]
    fn damage_starts_past_the_safe_zone() {
        let border = centered_border(100.0);
        assert_eq!(border.damage_at(0.0, 0.0), None);
        assert_eq!(border.damage_at(54.0, 0.0), None);
        assert_eq!(border.damage_at(56.0, 0.0), Some(1.0));
        assert_eq!(border.damage_at(0.0, -105.0), Some(10.0));
    }

    /// `find_safe_location` only falls through to the `clamp_block` fallback
    /// because a zero-width border rejects every candidate it scans: `contains`
    /// reduces to `x >= center && x < center`, which no coordinate satisfies.
    #[test]
    fn a_zero_width_border_contains_no_block() {
        let border = centered_border(0.0);

        assert!(!border.contains_block(0, 0));
        assert!(
            (-32..=32).all(|x| (-32..=32).all(|z| !border.contains_block(x, z))),
            "a zero-width border should contain no block in the portal search area"
        );
    }

    /// `/worldborder set 0` is accepted, because the command's consumer is
    /// `BoundedNumArgumentConsumer::new().min(0.0)` and that bound is inclusive.
    #[test]
    fn clamp_block_handles_a_zero_width_border() {
        let border = centered_border(0.0);

        assert_eq!(border.clamp_block(0, 0), (0, 0));
        assert_eq!(border.clamp_block(100, -100), (0, 0));
    }

    /// A centre off the block grid puts both edges inside the same block, so the
    /// border spans no block boundary even though its diameter is not zero.
    #[test]
    fn clamp_block_handles_a_border_narrower_than_one_block() {
        let border = Worldborder::new(0.5, 0.5, 0.5);

        assert_eq!(border.clamp_block(100, -100), (0, 0));
    }

    #[test]
    fn clamp_block_still_clamps_a_normal_border() {
        let border = centered_border(10.0);

        assert_eq!(border.clamp_block(100, 100), (4, 4));
        assert_eq!(border.clamp_block(-100, -100), (-5, -5));
        assert_eq!(border.clamp_block(2, -3), (2, -3));
    }

    #[test]
    fn is_within_bounds_aabb_checks_unrounded_border_edges() {
        let border = centered_border(3.0); // [-1.5, 1.5)
        let inside = BoundingBox::new(Vector3::new(-1.5, 0.0, -1.5), Vector3::new(1.5, 2.0, 1.5));
        let crossing_max =
            BoundingBox::new(Vector3::new(1.0, 0.0, 0.0), Vector3::new(1.51, 2.0, 1.0));
        let outside_min =
            BoundingBox::new(Vector3::new(-1.51, 0.0, 0.0), Vector3::new(0.0, 2.0, 1.0));

        assert!(border.is_within_bounds_aabb(&inside));
        assert!(!border.is_within_bounds_aabb(&crossing_max));
        assert!(!border.is_within_bounds_aabb(&outside_min));
    }

    #[test]
    fn contains_chunk_matches_chunk_edges() {
        let border = centered_border(32.0); // [-16.0, 16.0): chunks (-1..=0, -1..=0)
        assert!(border.contains_chunk(0, 0));
        assert!(border.contains_chunk(-1, -1));
        assert!(!border.contains_chunk(1, 0));
        assert!(!border.contains_chunk(-2, 0));

        let border = centered_border(200.0); // [-100, 100)
        assert!(border.contains_chunk(5, -6));
        assert!(!border.contains_chunk(6, 0)); // X = 96..=111
        assert!(!border.contains_chunk(0, -7)); // Z = -112..=-97
    }
}
