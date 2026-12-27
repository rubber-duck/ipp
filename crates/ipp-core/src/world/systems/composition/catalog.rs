//! One catalogue of compiled factories. Each `system_factory!` declaration pairs
//! its System's stable ID and concrete return type at compile time.

use super::{SystemFactories, SystemFactory};
use crate::systems::{
    animation, asset_dependencies, camera, canvas, constraints, data_bindings, geometry, gui,
    hierarchy, lifecycle_publisher, look_at, particles, physics, plot, render, skeleton, skinning,
    surface, world_attachment,
};
use std::sync::Arc;

impl SystemFactories {
    pub(crate) fn compiled(extensions: physics::PhysicsExtensions) -> Self {
        Self::new(builtins(physics::PhysicsSystemFactory::with_extensions(
            extensions,
        )))
        .expect("valid compiled factory graph")
    }
}

/// Inspect the default catalogue in registration order.
pub fn compiled_system_factories() -> Vec<Arc<dyn SystemFactory>> {
    builtins(Default::default())
}

fn builtins(physics: physics::PhysicsSystemFactory) -> Vec<Arc<dyn SystemFactory>> {
    vec![
        Arc::new(world_attachment::WorldAttachmentSystemFactory),
        Arc::new(lifecycle_publisher::LifecyclePublisherSystemFactory),
        Arc::new(animation::AnimationSystemFactory),
        Arc::new(constraints::ConstraintSystemFactory),
        Arc::new(asset_dependencies::AssetDependencySystemFactory),
        Arc::new(skeleton::SkeletonSystemFactory),
        Arc::new(skinning::SkinningSystemFactory),
        Arc::new(hierarchy::HierarchySystemFactory),
        Arc::new(look_at::LookAtSystemFactory),
        Arc::new(hierarchy::FinalPropagationSystemFactory),
        Arc::new(geometry::GeometrySystemFactory),
        Arc::new(camera::CameraSystemFactory),
        Arc::new(data_bindings::DataBindingSystemFactory),
        Arc::new(plot::PlotSystemFactory),
        Arc::new(particles::ParticleSystemFactory),
        Arc::new(physics),
        Arc::new(surface::SurfaceSystemFactory),
        Arc::new(canvas::CanvasSystemFactory),
        Arc::new(gui::GuiSystemFactory),
        Arc::new(gui::GuiLayoutSystemFactory),
        Arc::new(render::RenderSystemFactory),
    ]
}
