//! Owned material, palette, particle and light inputs for immutable submissions.

use super::{DebugRenderItem, Light, RenderItem, RenderSystem};
use crate::services::asset_management::{AssetKey, formats::shader::SHADER_TYPE};
use crate::{ComponentValue, DynamicValue, EntityId, ErrorReason, WorldContext};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
/// Resolved property data requiring no live source-name lookup.
pub enum PublishedMaterialProperty {
    /// Owned numeric or scalar value.
    Value(DynamicValue),
    /// Exact decoded resource, or explicitly unavailable selection.
    Resource(Option<AssetKey>),
}

#[derive(Clone, Debug, Default, PartialEq)]
/// Final material policy and resolved inputs for a completed draw.
pub struct PublishedCustomMaterial {
    /// Exact available immutable shader definition.
    pub shader: Option<AssetKey>,
    /// Resolved opaque, cutout or blend policy.
    pub alpha_mode: u32,
    /// Effective cutout threshold.
    pub alpha_cutoff: f32,
    /// Whether standard lighting inputs are requested.
    pub receives_light: bool,
    /// Whether shadow reception is requested.
    pub receives_shadows: bool,
    /// Whether shadow casting is requested.
    pub casts_shadows: bool,
    /// Whether the producer promises bounds enclose custom deformation.
    pub conservative_bounds: bool,
    /// Optional local Y coordinate of a horizontal reflection plane.
    pub reflection_y: Option<f32>,
    /// Owned effective named inputs, including exact resource identities.
    pub properties: BTreeMap<std::sync::Arc<str>, PublishedMaterialProperty>,
}

#[derive(Clone, Debug, PartialEq)]
/// Complete non-Surface draw input with no component rereads.
pub struct PublishedRenderItem {
    /// Final mesh, material, placement and per-particle values.
    pub item: RenderItem,
    /// Captured presentation component lifetime.
    pub incarnation: u64,
    /// Owned custom policy and resolved property values.
    pub custom: Option<PublishedCustomMaterial>,
    /// Owned final skin palette, independent of later pose evaluation.
    pub palette: Option<Vec<[f32; 16]>>,
}

#[derive(Clone, Debug, PartialEq)]
/// Owned direct-light input, transformed during domain composition.
pub struct PublishedLight {
    /// World-local light owner.
    pub entity: EntityId,
    /// Captured presentation component lifetime.
    pub incarnation: u64,
    /// Final World-local light placement.
    pub model: [f32; 16],
    /// Effective light parameters.
    pub light: Light,
}

#[derive(Clone, Debug, Default, PartialEq)]
/// Immutable mesh/debug/light inputs; Surface and GUI producers remain separate.
pub struct RenderPublication {
    /// Complete entity-ordered mesh and particle draws.
    pub items: Vec<PublishedRenderItem>,
    /// All valid derived debug parts with individual visibility and color provenance.
    /// Containing-camera policy is deliberately unresolved, including while frozen.
    pub debug: Vec<DebugRenderItem>,
    /// All direct lights for composition after descendants complete.
    pub lights: Vec<PublishedLight>,
    /// Containing-domain settings; spatial descendants do not override them.
    pub state: crate::RenderState,
}

/// Capture an entity's authored custom material and retain its exact resources.
/// Shared by ordinary render items and Plot-owned generated mesh draws.
pub(crate) fn publish_custom_material(
    world: &WorldContext<'_>,
    entity: EntityId,
    output: &mut crate::host::WorldOutputBuilder<'_>,
    published: &mut Option<PublishedCustomMaterial>,
) {
    let available = |key: AssetKey| {
        world
            .asset_resources()
            .get(key)
            .is_some_and(|provider| provider.data().is_some())
    };

    let Some(value) = world.custom_material(entity) else {
        *published = None;
        return;
    };
    let published = published.get_or_insert_with(Default::default);
    {
        let shader = world
            .asset_source_key(SHADER_TYPE, &value.source, value.variant)
            .filter(|key| available(*key));
        if let Some(key) = shader {
            output.retain(key);
        }
        published
            .properties
            .retain(|name, _| value.properties.descriptors().contains_key(name));
        for name in value.properties.descriptors().keys() {
            let Some(property) = value.properties.get(name) else {
                continue;
            };
            let property = if let DynamicValue::Asset(source) = property {
                let key = world
                    .asset_source_key(source.kind, &source.uri, source.variant)
                    .filter(|key| available(*key));
                if let Some(key) = key {
                    output.retain(key);
                }
                PublishedMaterialProperty::Resource(key)
            } else {
                PublishedMaterialProperty::Value(property)
            };
            published.properties.insert(name.clone(), property);
        }
        published.shader = shader;
        published.alpha_mode = value.alpha_mode;
        published.alpha_cutoff = value.alpha_cutoff;
        published.receives_light = value.receives_light;
        published.receives_shadows = value.receives_shadows;
        published.casts_shadows = value.casts_shadows;
        published.conservative_bounds = value.conservative_bounds;
        published.reflection_y = value.reflect_planar.then_some(value.reflection_y);
    }
}

impl RenderSystem {
    pub(super) fn publish(
        &self,
        world: &WorldContext<'_>,
        output: &mut crate::host::WorldOutputBuilder<'_>,
    ) -> Result<(), ErrorReason> {
        output.update_chunk::<RenderPublication>(Self::ID, |publication, output| {
            let mut presentation = crate::systems::hierarchy::PresentationEligibility::default();
            let items = &mut publication.items;
            let mut count = 0;
            for item in &self.state.items {
                if !presentation.open(world.world, item.entity) {
                    continue;
                }
                let record = &world.world.state.entities[&item.entity];
                let component = ComponentValue::MESH_INSTANCE;
                let component = if let Some(particle) = item.particle {
                    if particle.sprite {
                        ComponentValue::PARTICLE_SPRITE
                    } else {
                        ComponentValue::PARTICLE_MESH
                    }
                } else {
                    component
                };
                let incarnation = record
                    .input(component)
                    .ok_or(ErrorReason::MissingComponent)?
                    .incarnation;
                if item.mesh.asset != 0 {
                    output.retain(AssetKey::from_u64(item.mesh.asset));
                }
                if let Some(texture) = item.texture {
                    output.retain(AssetKey::from_u64(texture.asset));
                }
                if let Some((pose, _)) = item.pose {
                    output.retain(AssetKey::from_u64(pose.asset));
                }
                if items.len() == count {
                    items.push(PublishedRenderItem {
                        item: *item,
                        incarnation,
                        custom: None,
                        palette: None,
                    });
                }
                let published = &mut items[count];
                published.item = *item;
                published.incarnation = incarnation;
                publish_custom_material(world, item.entity, output, &mut published.custom);
                match world.skin_palette(item.entity) {
                    Some(palette) => {
                        let stored = published.palette.get_or_insert_with(Vec::new);
                        stored.clear();
                        stored.extend_from_slice(palette);
                    }
                    None => published.palette = None,
                }
                count += 1;
            }
            items.truncate(count);
            publication.lights.clear();
            publication
                .lights
                .extend(world.light_items().filter_map(|(entity, model, light)| {
                    if !presentation.open(world.world, entity) {
                        return None;
                    }
                    Some(PublishedLight {
                        entity,
                        incarnation: world
                            .world
                            .state
                            .entities
                            .get(&entity)?
                            .input(ComponentValue::LIGHT)?
                            .incarnation,
                        model,
                        light,
                    })
                }));
            publication.debug.clear();
            publication.debug.extend(
                self.state
                    .debug_items
                    .iter()
                    .filter(|item| presentation.open(world.world, item.entity))
                    .cloned(),
            );
            publication.state = self.state.render_state;
            Ok(())
        })
    }
}
