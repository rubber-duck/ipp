//! Explicit completed-view CPU queries, independent of input and presentation authority.

use crate::host::*;
use crate::{
    WorldPlane,
    systems::camera::{
        CameraNavigationCommand, CameraProjectionView, CameraPublication, CameraViewMotion,
    },
};

/// Either a current selected root or an explicitly retained historical CPU view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewQueryTarget {
    /// Current or exact CPU source fenced by an exact root generation, including equal rebinds.
    BoundView {
        /// Exact previously acknowledged root configuration.
        binding: RootOutputBinding,
        /// None selects current completed state at execution; Some requires this exact source.
        publication: Option<WorldPublicationId>,
    },
    /// The current root must still select this exact output and viewport.
    RootView {
        /// Exact producer, never an active-camera fallback.
        output: OutputRef,
        /// Caller-observed dimensions and display scale.
        expected_viewport: WorldViewport,
    },
    /// Historical CPU access only; this does not assert completed presentation.
    PublicationView {
        /// Exact live producer of the retained output.
        output: OutputRef,
        /// Exact still-available completed publication.
        publication: WorldPublicationId,
        /// Explicit projection dimensions and display scale.
        viewport: WorldViewport,
    },
}

/// Exact inputs used by a completed-view CPU query, not a presentation fence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewDescriptor {
    /// Exact selected output lifetime.
    pub output: OutputRef,
    /// Exact publication read by the query.
    pub publication: WorldPublicationId,
    /// Physical dimensions used to project frozen camera inputs.
    pub viewport: WorldViewport,
}

/// A World-qualified hit and its containing camera-domain position.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPickHit {
    /// Exact producing World, entity, component incarnation and publication.
    pub identity: PublishedSceneHit,
    /// Position in the selected camera domain, including composed placement.
    pub position: [f32; 3],
    /// Optional camera-facing drag plane in the selected domain.
    pub view_plane: Option<WorldPlane>,
}

impl WorldPublicationId {
    /// Host-qualified transport identity; constructing a query requires Host resolution.
    pub fn identity(self) -> (u64, u64) {
        (self.host, self.revision)
    }
}

impl HostRuntime {
    /// Resolve untrusted publication syntax only while the exact CPU history is available.
    pub fn resolve_publication_ref(
        &self,
        host: u64,
        revision: u64,
    ) -> Result<WorldPublicationId, ErrorReason> {
        let identity = WorldPublicationId {
            host,
            revision,
        };
        self.publication(identity)
            .map(|value| value.id)
            .ok_or(ErrorReason::InvalidEntity)
    }

    /// Resolve a view after ordered admission and the Host frame, without reading live components.
    pub fn resolve_view(&self, target: ViewQueryTarget) -> Result<ViewDescriptor, ErrorReason> {
        let (output, publication, viewport) = match target {
            ViewQueryTarget::BoundView {
                binding,
                publication,
            } => {
                if self.root_output_binding(binding.output.world())? != Some(binding) {
                    return Err(ErrorReason::InvalidEntity);
                }
                let publication = publication
                    .or_else(|| {
                        self.root_output(binding.output.world().id())
                            .map(|(_, _, publication)| publication)
                    })
                    .ok_or(ErrorReason::InvalidEntity)?;
                (binding.output, publication, binding.viewport)
            }
            ViewQueryTarget::RootView {
                output,
                expected_viewport,
            } => {
                let (current, viewport, publication) = self
                    .root_output(output.world().id())
                    .ok_or(ErrorReason::InvalidEntity)?;
                if current != output {
                    return Err(ErrorReason::InvalidEntity);
                }
                if viewport != expected_viewport {
                    return Err(ErrorReason::InvalidViewport);
                }
                (output, publication, viewport)
            }
            ViewQueryTarget::PublicationView {
                output,
                publication,
                viewport,
            } => (output, publication, viewport),
        };
        viewport
            .validate()
            .map_err(|_| ErrorReason::InvalidViewport)?;
        self.output(publication, output)
            .ok_or(ErrorReason::InvalidEntity)?;
        Ok(ViewDescriptor {
            output,
            publication,
            viewport,
        })
    }

    fn resolve_pick_view(
        &self,
        target: ViewQueryTarget,
        point: [f32; 2],
    ) -> Result<ViewDescriptor, ErrorReason> {
        if !point
            .iter()
            .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
        {
            return Err(ErrorReason::InvalidViewport);
        }

        self.resolve_view(target)
    }

    /// Pick composed frozen geometry with the frozen camera's affine clipping interval.
    pub fn pick_view(
        &self,
        target: ViewQueryTarget,
        point: [f32; 2],
        include_view_plane: bool,
    ) -> Result<(ViewDescriptor, Option<ViewPickHit>), ErrorReason> {
        let view = self.resolve_pick_view(target, point)?;
        if view.output.kind() == OutputKind::Canvas {
            let canvas = self
                .output(view.publication, view.output)
                .and_then(|chunk| chunk.data::<crate::systems::canvas::CanvasPublication>())
                .ok_or(ErrorReason::InvalidEntity)?;
            let logical = [
                point[0] * canvas.logical_extent[0],
                point[1] * canvas.logical_extent[1],
            ];
            let hit = self
                .pick_canvas_plot(view.publication, view.output, logical, Vec::new(), None)?
                .map(|identity| ViewPickHit {
                    identity,
                    position: [logical[0], logical[1], 0.0],
                    view_plane: None,
                });
            return Ok((view, hit));
        }

        let hit = self.pick_camera_hit(view, &[], point, include_view_plane)?;
        Ok((view, hit))
    }

    /// Intersect the frozen camera ray with an explicit plane in its camera domain.
    pub fn project_view(
        &self,
        target: ViewQueryTarget,
        point: [f32; 2],
        plane: WorldPlane,
    ) -> Result<(ViewDescriptor, Option<[f32; 3]>), ErrorReason> {
        let view = self.resolve_view(target)?;
        if view.output.kind() != OutputKind::Camera {
            return Err(ErrorReason::UnsupportedDependency);
        }

        let (_, position) = self.project_camera_at(view, &[], point, plane)?;
        Ok((view, position))
    }

    /// Resolve an explicit completed Camera path without borrowing mutable World components.
    pub fn resolve_camera_view(
        &self,
        root: ViewQueryTarget,
        path: &[WorldAttachmentToken],
    ) -> Result<CameraProjectionView, ErrorReason> {
        let (view, camera) = self.camera_source(self.resolve_view(root)?, path)?;
        camera.prepare_for_extent(view.extent)?;
        Ok(view)
    }

    // Picking and projection validate the physical extent when constructing
    // the ray. Resolve the publication once and borrow its frozen camera.
    fn camera_source(
        &self,
        root: ViewDescriptor,
        path: &[WorldAttachmentToken],
    ) -> Result<(CameraProjectionView, &CameraPublication), ErrorReason> {
        let mut output = root.output;
        let mut publication = self
            .publication(root.publication)
            .ok_or(ErrorReason::InvalidEntity)?;
        let mut extent = [
            f64::from(root.viewport.width),
            f64::from(root.viewport.height),
        ];
        for token in path {
            let edge = publication
                .attachments
                .iter()
                .find(|edge| &edge.token == token)
                .ok_or(ErrorReason::InvalidEntity)?;
            if edge.placement_output.is_some_and(|owner| owner != output)
                || (output.kind() == OutputKind::Canvas && edge.placement_output != Some(output))
            {
                return Err(ErrorReason::InvalidEntity);
            }
            publication = self
                .attached_publication(edge)
                .ok_or(ErrorReason::InvalidEntity)?;
            if edge.mode != WorldAttachmentMode::Spatial {
                output = edge.output.ok_or(ErrorReason::InvalidEntity)?;
                extent = edge.surface_extent.ok_or(ErrorReason::InvalidGeometry)?;
            }
        }
        let camera = self
            .output(publication.id, output)
            .and_then(|chunk| chunk.data::<CameraPublication>())
            .ok_or(ErrorReason::InvalidEntity)?;

        let view = CameraProjectionView {
            root,
            output,
            publication: publication.id,
            extent,
            path: path.into(),
        };
        Ok((view, camera))
    }

    /// Project normalized coordinates in the selected nested Camera domain onto its explicit plane.
    pub fn project_camera_view(
        &self,
        root: ViewQueryTarget,
        path: &[WorldAttachmentToken],
        point: [f32; 2],
        plane: WorldPlane,
    ) -> Result<(CameraProjectionView, Option<[f32; 3]>), ErrorReason> {
        self.project_camera_at(self.resolve_view(root)?, path, point, plane)
    }

    fn project_camera_at(
        &self,
        root: ViewDescriptor,
        path: &[WorldAttachmentToken],
        point: [f32; 2],
        plane: WorldPlane,
    ) -> Result<(CameraProjectionView, Option<[f32; 3]>), ErrorReason> {
        let (view, camera) = self.camera_source(root, path)?;
        let position = camera.project_for_extent(point, view.extent, plane)?;
        Ok((view, position))
    }

    /// Pick explicit geometry inside this Camera domain, returning its World-qualified identity.
    pub fn pick_camera_view(
        &self,
        root: ViewQueryTarget,
        path: &[WorldAttachmentToken],
        point: [f32; 2],
    ) -> Result<(CameraProjectionView, Option<PublishedSceneHit>), ErrorReason> {
        let (view, camera) = self.camera_source(self.resolve_view(root)?, path)?;
        let ray = camera.ray_for_extent(point, view.extent)?;
        let hit =
            self.pick_publication(view.publication, view.output, &ray.ray, ray.near, ray.far)?;
        Ok((view, hit))
    }

    /// Pick in the selected Camera domain, with a plane for scene-local dragging.
    pub fn pick_camera_domain(
        &self,
        root: ViewQueryTarget,
        path: &[WorldAttachmentToken],
        point: [f32; 2],
        include_view_plane: bool,
    ) -> Result<(ViewDescriptor, Option<ViewPickHit>), ErrorReason> {
        let view = self.resolve_pick_view(root, point)?;
        let hit = self.pick_camera_hit(view, path, point, include_view_plane)?;
        Ok((view, hit))
    }

    fn pick_camera_hit(
        &self,
        root: ViewDescriptor,
        path: &[WorldAttachmentToken],
        point: [f32; 2],
        include_view_plane: bool,
    ) -> Result<Option<ViewPickHit>, ErrorReason> {
        let (view, camera) = self.camera_source(root, path)?;
        let ray = camera.ray_for_extent(point, view.extent)?;
        let Some(mut identity) =
            self.pick_publication(view.publication, view.output, &ray.ray, ray.near, ray.far)?
        else {
            return Ok(None);
        };

        let position = ray.position_at(identity.hit.distance)?;
        let view_plane = include_view_plane.then(|| camera.view_plane(position));
        if !path.is_empty() {
            let mut composed_path: Vec<_> = path
                .iter()
                .map(|token| (token.parent(), token.anchor()))
                .collect();
            composed_path.append(&mut identity.path);
            identity.path = composed_path;
        }

        Ok(Some(ViewPickHit {
            identity,
            position,
            view_plane,
        }))
    }

    /// Prepare a normal queued CameraSystem command. No evaluation or authoring occurs here.
    /// No source constraint reads current completed state at mutation; an exact source never falls back.
    pub fn camera_navigation(
        &self,
        binding: RootOutputBinding,
        publication: Option<WorldPublicationId>,
        path: &[WorldAttachmentToken],
        motion: CameraViewMotion,
    ) -> Result<CameraNavigationCommand, ErrorReason> {
        let view = self.resolve_camera_view(
            ViewQueryTarget::BoundView {
                binding,
                publication,
            },
            path,
        )?;
        Ok(CameraNavigationCommand::from_view(
            binding,
            view,
            motion,
            publication.is_some(),
        ))
    }
}
