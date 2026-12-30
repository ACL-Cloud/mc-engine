//! What plugins may ask about while they handle an event and the world does not hold: an entity
//! that is not added yet, or the source of a damage.
use std::sync::{Arc, Mutex, PoisonError};

use pumpkin_data::entity::EntityType;
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use uuid::Uuid;

use crate::entity::EntityBase;

/// The direct source of a damage. It may have left the world already, like primed TNT.
#[derive(Clone)]
pub struct Damager {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub entity_type: &'static EntityType,
    pub position: Vector3<f64>,
}

#[derive(Clone)]
pub struct DamageSource {
    /// The entity that takes the damage.
    pub entity_id: i32,
    pub damager: Option<Damager>,
    /// The entity behind the damager, when it is another one.
    pub cause: Option<Uuid>,
    pub block: Option<BlockPos>,
}

#[derive(Default)]
pub struct EventContext {
    entities: Mutex<Vec<Arc<dyn EntityBase>>>,
    damages: Mutex<Vec<DamageSource>>,
}

impl EventContext {
    /// Runs `event` while plugins can look `entity` up.
    pub fn with_entity<R>(&self, entity: &Arc<dyn EntityBase>, event: impl FnOnce() -> R) -> R {
        let id = entity.get_entity().entity_id;
        self.entities
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(entity.clone());
        let result = event();
        let mut entities = self.entities.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = entities
            .iter()
            .rposition(|e| e.get_entity().entity_id == id)
        {
            entities.remove(index);
        }
        result
    }

    /// The entity of an event under way that matches, if it is not in the world.
    pub fn entity(&self, matches: impl Fn(&dyn EntityBase) -> bool) -> Option<Arc<dyn EntityBase>> {
        self.entities
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .rev()
            .find(|e| matches(e.as_ref()))
            .cloned()
    }

    /// Runs `event` while plugins can ask where the damage comes from.
    pub fn with_damage<R>(&self, source: DamageSource, event: impl FnOnce() -> R) -> R {
        let id = source.entity_id;
        self.damages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(source);
        let result = event();
        let mut damages = self.damages.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = damages.iter().rposition(|d| d.entity_id == id) {
            damages.remove(index);
        }
        result
    }

    /// The source of the damage event under way for this entity.
    pub fn damage_source(&self, entity_id: i32) -> Option<DamageSource> {
        self.damages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .rev()
            .find(|d| d.entity_id == entity_id)
            .cloned()
    }
}
