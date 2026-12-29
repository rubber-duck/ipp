//! Camera-domain inputs over immutable spatial publications.

use ipp_core::{
    HostRuntime, OutputRef, PublishedSceneVisit, PublishedWorldAttachment, WorldAttachmentMode,
    WorldPublication, WorldPublicationId,
    math::multiply,
    systems::{
        geometry::{GeometryBounds, GeometryPlane, GeometryPublication, GeometrySystem},
        plot::{PlotPublication, PlotPublishedMesh},
        render::{
            PublishedCustomMaterial, PublishedRenderItem, RenderPublication,
            plot_presentation::{RenderEntity, ScenePlotPlane},
        },
    },
};

use crate::lighting::InvalidCamera;

/// A visible candidate output anchored in the selected Camera domain.
pub struct SurfaceVisit<'a> {
    /// Immutable attachment, including its geometry and caching policy.
    pub edge: &'a PublishedWorldAttachment,
    /// Attachment producer lifetime used for tie breaking.
    pub entity: RenderEntity,
    /// Attached output and its exact completed publication.
    pub output: OutputRef,
    /// Publication that supplies the output.
    pub publication: WorldPublicationId,
    /// Surface-local to Camera domain.
    pub model: [f32; 16],
    /// Visibility including separated Canvas layers.
    pub visible: bool,
    /// Whether this placement can receive input.
    pub interaction_eligible: bool,
    /// Storage request for the current placement in its Camera budget.
    pub request: Option<crate::surface_budget::SurfaceRequest<crate::canvas_images::CanvasContent>>,
}

/// Visit only image-producing attachments of this Camera in publication order.
pub fn surfaces<'a>(
    host: &HostRuntime,
    visit: &PublishedSceneVisit<'a, '_>,
    planes: &[GeometryPlane; 6],
    output: OutputRef,
    placement: [f32; 16],
) -> impl Iterator<Item = SurfaceVisit<'a>> {
    let source = visit.publication;
    source.attachments.iter().filter_map(move |edge| {
        if edge.mode == WorldAttachmentMode::Spatial
            || edge.placement_output.is_some_and(|owner| owner != output)
        {
            return None;
        }
        Some(SurfaceVisit {
            entity: RenderEntity {
                world: source.world,
                entity: edge.anchor,
                incarnation: edge.surface_incarnation.unwrap_or(0),
            },
            edge,
            visible: crate::canvas::surface_visible(host, visit, edge, planes),
            interaction_eligible: crate::canvas::surface_interaction_eligible(
                host,
                visit,
                edge.output?,
            ),
            request: None,
            output: edge.output?,
            publication: host.attached_publication(edge)?.id,
            model: multiply(placement, edge.placement.map(|v| v as f32)),
        })
    })
}

/// Keep culled draws available to the shadow pass. Unknown bounds are visible.
pub fn items<'a>(
    visit: &PublishedSceneVisit<'a, '_>,
    scene: &'a RenderPublication,
    frustum: [GeometryPlane; 6],
) -> impl Iterator<Item = (&'a PublishedRenderItem, RenderEntity, bool)> {
    let source = visit.publication;
    let geometry = source
        .chunk(GeometrySystem::ID)
        .and_then(|c| c.data::<GeometryPublication>());
    let planes = frustum.map(|plane| visit.placement.local_plane(&plane));
    scene.items.iter().map(move |item| {
        let entity = RenderEntity {
            world: source.world,
            entity: item.item.entity,
            incarnation: item.incarnation,
        };
        let culled = item.item.particle.is_none()
            && item.custom.as_ref().is_none_or(|m| m.conservative_bounds)
            && geometry.is_some_and(|g| {
                g.entities
                    .binary_search_by_key(&entity.entity, |e| e.entity)
                    .is_ok_and(|i| {
                        g.entities[i]
                            .culling
                            .as_ref()
                            .is_some_and(|shape| !shape.intersects_frustum(&planes))
                    })
            });
        (item, entity, culled)
    })
}

/// One Plot contribution and its placement in the Camera domain.
pub type Plots<'a> = (&'a WorldPublication, [f32; 16], &'a PlotPublication);

/// Resolve chart-local annotation layout in the same Camera space as the meshes.
pub fn plot_planes<'a>(
    plots: &[Plots<'a>],
    camera: [f32; 16],
) -> Result<Vec<ScenePlotPlane<'a>>, InvalidCamera> {
    let mut planes = Vec::new();
    for &(source, placement, plots) in plots {
        for chart in &plots.charts {
            let chart_model = multiply(placement, chart.model);
            for plane in chart.planes.iter() {
                let model = multiply(chart_model, plane.model);
                planes.push(
                    ScenePlotPlane::from_chart(source, chart, plane, chart_model, model, camera)
                        .map_err(|_| InvalidCamera)?,
                );
            }
        }
    }
    Ok(planes)
}

/// Resolve the material only for streams actually supplied by a Plot mesh.
pub fn plot_material<'a, T>(
    plot: &'a PlotPublishedMesh,
    resolve: impl FnOnce(&'a PublishedCustomMaterial, u32) -> Option<T>,
) -> Option<T> {
    let streams = plot.geometry.meshes[plot.mesh_index].material.as_ref()?;
    let attributes = u32::from(!streams.colors.is_empty())
        | (u32::from(!streams.uvs.is_empty()) << 1)
        | (u32::from(!streams.normals.is_empty()) << 2);
    resolve(plot.render.custom.as_ref()?, attributes)
}
