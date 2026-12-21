//! Explicit completed camera domains and producer navigation, without presentation ownership.

use super::{CameraMotion, CameraSystem};
use crate::{
    ErrorReason, HostIngressView, OutputRef, RootOutputBinding, ViewDescriptor,
    WorldAttachmentMode, WorldAttachmentToken, WorldPublicationId, WorldRef,
};

/// Gesture deltas; projection dimensions come from the validated view, never client target pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraViewMotion {
    /// Orbit about the producer camera's focus pivot.
    Rotate {
        /// Camera-local up rotation in radians.
        yaw: f32,
        /// Camera-local right rotation in radians after yaw.
        pitch: f32,
    },
    /// Turn about the producer camera's own position, retaining projection.
    Turn {
        /// Camera-local up rotation in radians.
        yaw: f32,
        /// Camera-local right rotation in radians after yaw.
        pitch: f32,
    },
    /// Move the scene with normalized view-plane deltas.
    Pan {
        /// Horizontal delta, positive right.
        x: f32,
        /// Vertical delta, positive down.
        y: f32,
    },
    /// Scale the producer focus distance or orthographic extent.
    Zoom {
        /// Natural logarithmic factor; positive moves outward.
        amount: f32,
    },
}

/// Resolved CPU projection inputs. This is not a renderer completion or action authority token.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraProjectionView {
    /// Exact source root and caller dimensions.
    pub root: ViewDescriptor,
    /// Camera selected by the completed path.
    pub output: OutputRef,
    /// Camera's still-available source publication.
    pub publication: WorldPublicationId,
    /// Root pixel extent or containing Surface physical extent.
    pub extent: [f64; 2],
    /// Root-to-Camera applied edge identities; no current World-value mirror.
    pub path: Vec<WorldAttachmentToken>,
}

/// Ordered view-qualified producer edit. Only Host validation constructs it.
pub struct CameraNavigationCommand {
    binding: RootOutputBinding,
    view: CameraProjectionView,
    motion: CameraViewMotion,
    exact_source: bool,
}

impl CameraNavigationCommand {
    pub(crate) fn from_view(
        binding: RootOutputBinding,
        view: CameraProjectionView,
        motion: CameraViewMotion,
        exact_source: bool,
    ) -> Self {
        Self {
            binding,
            view,
            motion,
            exact_source,
        }
    }

    /// Exact mutation destination; no fallback to CameraSystem's legacy active selection.
    pub fn output(&self) -> OutputRef {
        self.view.output
    }

    pub(super) fn world_references(&self, visit: &mut dyn FnMut(WorldRef)) {
        visit(self.binding.output.world());
        for token in &self.view.path {
            visit(token.parent());
            if let Some(child) = token.child() {
                visit(child);
            }
        }
        visit(self.view.output.world());
    }

    fn validate(&self, ingress: &HostIngressView<'_>) -> Result<[f64; 2], ErrorReason> {
        if ingress.root_binding(self.binding.output.world()) != Some(self.binding) {
            return Err(ErrorReason::InvalidEntity);
        }
        let mut publication = if self.exact_source {
            ingress.publication(self.view.root.publication)
        } else {
            ingress.latest_publication(self.binding.output.world())
        }
        .ok_or(ErrorReason::InvalidEntity)?;
        let mut output = self.binding.output;
        let mut extent = [
            f64::from(self.binding.viewport.width),
            f64::from(self.binding.viewport.height),
        ];
        let check_world = |world| {
            if ingress
                .world(world)
                .is_none_or(|world| world.fault().is_some())
            {
                Err(ErrorReason::InvalidEntity)
            } else {
                Ok(())
            }
        };
        check_world(publication.world)?;
        ingress
            .output(publication.id, output)
            .ok_or(ErrorReason::InvalidEntity)?;
        for token in &self.view.path {
            let edge = publication
                .attachments
                .iter()
                .find(|edge| &edge.token == token)
                .ok_or(ErrorReason::InvalidEntity)?;
            if edge.placement_output.is_some_and(|owner| owner != output) {
                return Err(ErrorReason::InvalidEntity);
            }
            if edge.mode != WorldAttachmentMode::Spatial {
                let parent = ingress
                    .world(publication.world)
                    .ok_or(ErrorReason::InvalidEntity)?;
                let geometry = edge
                    .surface_geometry
                    .as_ref()
                    .ok_or(ErrorReason::InvalidEntity)?;
                if !crate::systems::surface::publication_is_current(
                    parent,
                    edge.anchor,
                    geometry,
                    edge.surface_incarnation,
                ) {
                    return Err(ErrorReason::InvalidEntity);
                }
            }
            publication = ingress
                .attached_publication(edge)
                .ok_or(ErrorReason::InvalidEntity)?;
            check_world(publication.world)?;
            if edge.mode != WorldAttachmentMode::Spatial {
                output = edge.output.ok_or(ErrorReason::InvalidEntity)?;
                extent = edge.surface_extent.ok_or(ErrorReason::InvalidGeometry)?;
            }
        }
        if output != self.view.output
            || (self.exact_source && publication.id != self.view.publication)
        {
            return Err(ErrorReason::InvalidEntity);
        }
        ingress
            .output(publication.id, output)
            .ok_or(ErrorReason::InvalidEntity)?;
        Ok(extent)
    }

    pub(super) fn apply(
        &self,
        system: &mut CameraSystem,
        context: &mut crate::systems::SystemCommandContext<'_>,
    ) -> Result<(), ErrorReason> {
        let extent = self.validate(&context.host_ingress().ok_or(ErrorReason::InvalidEntity)?)?;
        if context.world.view().world_ref() != self.view.output.world() {
            return Err(ErrorReason::InvalidEntity);
        }
        let motion = match self.motion {
            CameraViewMotion::Rotate {
                yaw,
                pitch,
            } => CameraMotion::Rotate {
                yaw,
                pitch,
            },
            CameraViewMotion::Turn {
                yaw,
                pitch,
            } => CameraMotion::Turn {
                yaw,
                pitch,
            },
            CameraViewMotion::Pan {
                x,
                y,
            } => CameraMotion::Pan {
                x,
                y,
                width: 1,
                height: 1,
            },
            CameraViewMotion::Zoom {
                amount,
            } => CameraMotion::Zoom {
                amount,
            },
        };
        system.navigate_entity(
            &mut context.world,
            self.view
                .output
                .camera_entity()
                .ok_or(ErrorReason::InvalidEntity)?,
            motion,
            Some(extent),
        )
    }
}
