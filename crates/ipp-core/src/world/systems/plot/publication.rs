//! Camera-independent local geometry at the algorithm/retained-presentation boundary.

use super::PlotSystem;
use crate::services::asset_management::formats::drawing::FillRule;
use crate::services::asset_management::formats::quadratic::QuadraticContour;
use crate::services::data::DataRowId;
use std::sync::Arc;

/// Exact identity of a data mark, independent of source row position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlotRowIdentity {
    /// Stable authored series row slot.
    pub series: u32,
    /// Full source-row identity.
    pub row_id: DataRowId,
}

/// Compact local path geometry. Stroke segments retain their source order and gaps.
#[derive(Clone, Debug, PartialEq)]
pub enum PlotPathGeometry {
    /// Filled arbitrary quadratic outlines.
    Contours(Arc<[QuadraticContour]>),
    /// Union of filled triangles. Internal edges never blend independently.
    Fill(Arc<[[[f32; 2]; 3]]>),
    /// A union of round-capped segments, blended once for the complete paint.
    Stroke {
        /// Endpoint pairs in top-left/Y-down local coordinates.
        segments: Arc<[[f32; 4]]>,
        /// Half of the authored line width.
        radius: f32,
    },
}

/// Local filled or stroked path retained with a completed publication.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotPath {
    /// Local top-left/Y-down control-point enclosure.
    pub bounds: [f32; 4],
    /// Compact geometry; renderer packing does not change source-row identity.
    pub geometry: PlotPathGeometry,
    /// Winding convention for this paint.
    pub fill_rule: FillRule,
}

impl PlotPath {
    /// Whether there is no geometry to present.
    pub fn is_empty(&self) -> bool {
        match &self.geometry {
            PlotPathGeometry::Contours(contours) => contours.is_empty(),
            PlotPathGeometry::Fill(triangles) => triangles.is_empty(),
            PlotPathGeometry::Stroke {
                segments,
                ..
            } => segments.is_empty(),
        }
    }

    /// Whether the path uses compact stroke coverage.
    pub fn is_stroke(&self) -> bool {
        matches!(self.geometry, PlotPathGeometry::Stroke { .. })
    }

    /// Whether this path uses retained triangle-union coverage.
    pub fn is_fill(&self) -> bool {
        matches!(self.geometry, PlotPathGeometry::Fill(_))
    }

    /// Filled-contour reference for diagnostics and geometry equivalence checks.
    /// Ordinary stroke rendering consumes the compact segments directly.
    pub fn quadratic_contours(&self) -> std::borrow::Cow<'_, [QuadraticContour]> {
        match &self.geometry {
            PlotPathGeometry::Contours(contours) => std::borrow::Cow::Borrowed(contours),
            PlotPathGeometry::Fill(triangles) => {
                use crate::services::asset_management::formats::quadratic::QuadraticSegment;

                std::borrow::Cow::Owned(
                    triangles
                        .iter()
                        .map(|p| QuadraticContour {
                            start: p[0],
                            segments: p[1..]
                                .iter()
                                .map(|&to| QuadraticSegment::Line {
                                    to,
                                })
                                .collect(),
                        })
                        .collect(),
                )
            }
            PlotPathGeometry::Stroke {
                segments,
                radius,
            } => std::borrow::Cow::Owned(super::plots_2d::stroke_reference(segments, *radius)),
        }
    }

    /// Multiple filled outlines need internal-edge rejection for authored paints.
    pub fn overlapping_contours(&self) -> bool {
        matches!(&self.geometry, PlotPathGeometry::Contours(contours) if contours.len() > 1)
    }
}

/// One compact plane-local paint item. Parts are stable within this component.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotPrimitive {
    /// Whether this data mark opts into its chart entity's authored paint.
    pub data_mark: bool,
    /// Retained part identity, unrelated to painter order.
    pub part: u32,
    /// Local origin in top-left/Y-down plane coordinates.
    pub position: [f32; 2],
    /// Straight linear RGBA.
    pub color: [f32; 4],
    /// Paint geometry or source text to be measured by the shared font path.
    pub kind: PlotPrimitiveKind,
}

/// Shared compact geometry vocabulary; no primitive requires its own entity.
#[derive(Clone, Debug, PartialEq)]
#[allow(missing_docs)]
pub enum PlotPrimitiveKind {
    /// Axis shaft, painted separately from ticks, arrows, text and guides.
    AxisLine {
        size: [f32; 2],
        radius: f32,
    },
    /// Shared callout paint, separate from the data-mark material.
    CalloutBox {
        size: [f32; 2],
        radius: f32,
        border_width: f32,
    },
    /// Existing retained Canvas box pipeline.
    Box {
        size: [f32; 2],
        border_width: f32,
        border_color: [f32; 4],
    },
    /// Instanced shared Canvas contour (circles, sectors and decoration).
    Shape {
        size: [f32; 2],
        radius: [f32; 2],
        width: f32,
        shape: crate::systems::canvas::CanvasBoxShape,
    },
    /// Runtime-derived closed analytic path.
    Path(Arc<PlotPath>),
    /// Shared headless string layout, measured once per geometry change.
    Text {
        text: Arc<str>,
        font_size: f32,
    },
}

/// Retained ordinary triangle geometry, independent of GPU resources or asset IDs.
/// Split large results into chunks with at most 65535 vertices (u16 mesh indices).
#[derive(Clone, Debug, PartialEq)]
pub struct PlotMesh {
    /// Stable part identity within the chart.
    pub part: u32,
    /// Entity-local positions in metres.
    pub positions: Vec<[f32; 3]>,
    /// Per-vertex linear RGB; empty means white.
    pub colors: Vec<[f32; 3]>,
    /// Per-vertex local normals; empty selects unlit geometry.
    pub normals: Vec<[f32; 3]>,
    /// Optional unshaded data-mark streams; ordinary/default geometry remains unchanged.
    pub material: Option<PlotMeshMaterial>,
    /// Counter-clockwise triangles.
    pub indices: Vec<u16>,
    /// Straight linear material multiplier; alpha determines ordinary transparency.
    pub color: [f32; 4],
}

/// Derived body shading streams sharing the original positions and topology.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlotMeshMaterial {
    /// Unshaded per-vertex linear row colour, including interpolation on surfaces.
    pub colors: Vec<[f32; 3]>,
    /// Outward local face normals.
    pub normals: Vec<[f32; 3]>,
    /// Whole-face coordinates: rectangle 0..1, triangle X+2, radial cap X+4.
    pub uvs: Vec<[f32; 2]>,
    /// Data-body triangles eligible for the sibling custom material.
    pub data_indices: Vec<u16>,
    /// Ordinary edge/highlight triangles that keep their baked appearance.
    pub decoration_indices: Vec<u16>,
}

/// Immutable selection of a derived mesh's original or material topology.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlotMeshVariant {
    /// Complete original geometry and baked colours.
    #[default]
    Default,
    /// Data marks; renderer selects raw streams only for a usable custom candidate.
    Data,
    /// Original decoration geometry, independent of material availability.
    Decoration,
}

/// View orientation for immutable physical plane paint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlotPlaneFacing {
    /// Retained entity-local basis, used for grid and axis geometry.
    #[default]
    Fixed,
    /// Selected camera right/down basis about the retained data/world anchor.
    /// Only the presentation matrix changes; paint and glyph streams remain retained.
    Camera,
}

/// View-local arrangement role; this is derived presentation, never authored state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PlotPlaneLayout {
    /// Fixed grid/axis paint has no label arrangement.
    #[default]
    None,
    /// A Cartesian tick with X/Y/Z lane preference (0/1/2).
    Tick(u8),
    /// A Cartesian title placed outside its tick lane.
    Title(u8),
    /// A client-authored annotation panel about its data anchor.
    Callout,
    /// Retained unit strip joining its exact anchor to an arranged callout.
    Connector {
        /// Stable callout plane part in this same chart publication.
        panel: u32,
        /// Authored panel attachment in camera-right/down local units.
        endpoint: [f32; 2],
        /// Physical strip width before chart scaling.
        width: f32,
    },
}

/// Selected-view station policy over immutable chart-local paint.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PlotPlanePlacement {
    /// Preserve the authored physical station.
    #[default]
    Fixed,
    /// Move a Cartesian grid to the far bound of its normal axis.
    Grid {
        /// Physical chart enclosure.
        extent: [f32; 3],
        /// Normal axis X/Y/Z (0/1/2).
        normal: u8,
    },
    /// Preserve increasing coordinates on selected-view enclosure edges.
    Axis {
        /// Physical chart enclosure.
        extent: [f32; 3],
        /// Increasing data axis X/Y/Z (0/1/2).
        axis: u8,
        /// Adapt to this view; otherwise retain its last displayed perimeter station.
        adaptive: bool,
    },
    /// Pie bisector at the slice's own height, independent of authored offset direction.
    Radial {
        /// Chart-local slice centre at that slice's top height.
        center: [f32; 3],
        /// Outer rim on the slice bisector at the same height.
        rim: [f32; 3],
        /// Authored offset magnitude adds physical radial clearance, never a screen side.
        spacing: f32,
    },
}

/// Text/path/shape content on a physical scene-depth plane owned by Plot itself.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotPlane {
    /// Stable chart-local plane identity.
    pub part: u32,
    /// Plane-local top-left/Y-down content to entity-local affine, column-major.
    pub model: [f32; 16],
    /// Presentation orientation without changing the retained anchor or paint.
    pub facing: PlotPlaneFacing,
    /// View-local arrangement of immutable paint.
    pub layout: PlotPlaneLayout,
    /// Selected-view position; never changes local paint or source-row identity.
    pub placement: PlotPlanePlacement,
    /// Local content clipping rectangle.
    pub clip: [f32; 4],
    /// Ordered ordinary plane primitives.
    pub primitives: Vec<PlotPrimitive>,
}

/// Independent analytic hit geometry for an individual data mark.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotHit {
    /// Reported data mark identity.
    pub row: PlotRowIdentity,
    /// Compact geometry in chart-local coordinates.
    pub shape: PlotHitShape,
}

/// A bar's bounds before rotation, shared by its mesh and its picking solid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlotBarSolid {
    /// Lower corner in chart space before yaw.
    pub min: [f32; 3],
    /// Upper corner in chart space before yaw.
    pub max: [f32; 3],
    /// Inset of the top and bottom faces, in chart units.
    pub bevel: f32,
    /// Rotation in radians around the bar's vertical centreline.
    pub yaw: f32,
}

impl PlotBarSolid {
    pub(super) fn center_xz(&self) -> [f32; 2] {
        [0, 2].map(|i| self.min[i].midpoint(self.max[i]))
    }
}

/// Geometry used for row picking, independently of presentation visibility/materials.
#[derive(Clone, Debug, PartialEq)]
#[allow(missing_docs)]
pub enum PlotHitShape {
    /// One source interval's filled band, clipped to the Cartesian frame.
    Band {
        /// X, upper Y and lower Y at both ends; X may increase or decrease.
        ends: [[f32; 3]; 2],
        clip: [f32; 4],
    },
    /// Canvas-local rectangle.
    Rect([f32; 4]),
    /// Four clockwise Canvas corners shared with the painted bar.
    SlantedBar([[f32; 2]; 4]),
    /// Canvas-local circle.
    Circle {
        center: [f32; 2],
        radius: f32,
    },
    /// Canvas-local clockwise radial sector, angles in radians from twelve o'clock.
    Sector {
        center: [f32; 2],
        inner_radius: f32,
        radius: f32,
        start: f32,
        sweep: f32,
    },
    /// Entity-local 3D box.
    Box {
        min: [f32; 3],
        max: [f32; 3],
    },
    /// Closed bar with an optional turn and cap bevel.
    Bar(PlotBarSolid),
    /// Exact radial prism: clockwise +Y rotation from +Z, X/Z centre and absolute Y limits.
    RadialPrism {
        center: [f32; 3],
        radius: f32,
        start: f32,
        sweep: f32,
        min_y: f32,
        max_y: f32,
    },
    /// Entity-local 3D sphere.
    Sphere {
        center: [f32; 3],
        radius: f32,
    },
}

/// Compact source topology for depth-aware height-surface picking.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlotHeightPicking {
    pub(super) sites: Vec<([f32; 3], PlotRowIdentity)>,
    pub(super) faces: Vec<[usize; 3]>,
}

/// Complete local result. A successful result replaces all retained geometry atomically;
/// errors suppress stale output and never acknowledge the binding dirty flag.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlotPreparedGeometry {
    /// Ordered 2D primitives inserted into the ordinary Canvas entity walk.
    pub canvas: Vec<PlotPrimitive>,
    /// Ordinary scene meshes, retained across camera/transform changes.
    pub meshes: Vec<PlotMesh>,
    /// Shared scene-depth label/axis planes.
    pub planes: Vec<PlotPlane>,
    /// Independent compact row-picking shapes.
    pub hits: Vec<PlotHit>,
    /// Height samples and the connected faces shared with the displayed sheet.
    pub height_surface: PlotHeightPicking,
    /// Conservative chart-local 3D enclosure when scene geometry is present.
    pub bounds: Option<[[f32; 3]; 2]>,
}

impl Default for PlotMesh {
    fn default() -> Self {
        Self {
            part: 0,
            positions: Vec::new(),
            colors: Vec::new(),
            normals: Vec::new(),
            material: None,
            indices: Vec::new(),
            color: [1.0; 4],
        }
    }
}

impl PlotPrimitive {
    /// Opt this data mark into the chart entity's paint without changing its geometry.
    pub fn with_data_paint(mut self) -> Self {
        self.data_mark = true;
        self
    }

    /// A filled local box using the ordinary Canvas shape pipeline.
    pub fn box_fill(part: u32, position: [f32; 2], size: [f32; 2], color: [f32; 4]) -> Self {
        Self {
            data_mark: false,
            part,
            position,
            color,
            kind: PlotPrimitiveKind::Box {
                size,
                border_width: 0.0,
                border_color: [0.0; 4],
            },
        }
    }

    pub(super) fn axis_line(
        part: u32,
        position: [f32; 2],
        size: [f32; 2],
        radius: f32,
        color: [f32; 4],
    ) -> Self {
        Self {
            part,
            position,
            color,
            data_mark: false,
            kind: PlotPrimitiveKind::AxisLine {
                size,
                radius,
            },
        }
    }

    /// A generated analytic contour in top-left/Y-down local coordinates.
    pub fn path(part: u32, path: PlotPath, color: [f32; 4]) -> Self {
        Self {
            data_mark: false,
            part,
            position: [0.0; 2],
            color,
            kind: PlotPrimitiveKind::Path(Arc::new(path)),
        }
    }

    /// Source text; font identity and glyph layout are resolved by PlotSystem.
    pub fn text(
        part: u32,
        position: [f32; 2],
        text: impl Into<Arc<str>>,
        font_size: f32,
        color: [f32; 4],
    ) -> Self {
        Self {
            data_mark: false,
            part,
            position,
            color,
            kind: PlotPrimitiveKind::Text {
                text: text.into(),
                font_size,
            },
        }
    }
}

/// Completed local primitive data and entity placement for one Plot component lifetime.
#[derive(Clone, Debug)]
pub struct PlotPublishedChart {
    /// Exact ordinary producing component lifetime.
    pub target: crate::systems::canvas::CanvasTarget,
    /// Derived local output reused across camera and placement edits.
    pub geometry: Arc<PlotPreparedGeometry>,
    /// Completed final entity-local to World-local transform.
    pub model: [f32; 16],
    /// Prepared scene meshes through the ordinary material/draw contract.
    pub meshes: Vec<PlotPublishedMesh>,
    /// Shared paint for the axis shafts.
    pub axis_paint: Option<crate::systems::canvas::CanvasPaintInstance>,
    /// Shared panel shader, independent of data-mark materials.
    pub callout_paint: Option<crate::systems::canvas::CanvasPaintInstance>,
    /// Prepared shared plane paint (font glyphs included).
    pub planes: Arc<[PlotPublishedPlane]>,
}

/// Retained geometry beside an ordinary complete scene draw.
#[derive(Clone, Debug)]
pub struct PlotPublishedMesh {
    /// Complete ordinary mesh/material/placement draw inputs.
    pub render: crate::systems::render::PublishedRenderItem,
    /// Stable part and immutable local CPU mesh streams.
    pub geometry: Arc<PlotPreparedGeometry>,
    /// Mesh ordinal in the immutable complete local result.
    pub mesh_index: usize,
    /// Captured topology selection; no shader identities enter local geometry.
    pub variant: PlotMeshVariant,
}

// Every mesh chunk retains the same complete chart geometry. Comparing the
// unchanged allocation by value here would rescan all streams for every chunk
// on every publication, even when evaluation reused the immutable result.
fn same_geometry(left: &Arc<PlotPreparedGeometry>, right: &Arc<PlotPreparedGeometry>) -> bool {
    Arc::ptr_eq(left, right) || left == right
}

impl PartialEq for PlotPublishedChart {
    fn eq(&self, other: &Self) -> bool {
        self.target == other.target
            && self.callout_paint == other.callout_paint
            && self.axis_paint == other.axis_paint
            && self.model == other.model
            && same_geometry(&self.geometry, &other.geometry)
            && self.meshes.len() == other.meshes.len()
            && self.meshes.iter().zip(&other.meshes).all(|(left, right)| {
                left.mesh_index == right.mesh_index
                    && left.variant == right.variant
                    && left.render == right.render
                    && ((Arc::ptr_eq(&left.geometry, &self.geometry)
                        && Arc::ptr_eq(&right.geometry, &other.geometry))
                        || same_geometry(&left.geometry, &right.geometry))
            })
            && (Arc::ptr_eq(&self.planes, &other.planes) || self.planes == other.planes)
    }
}

impl PartialEq for PlotPublishedMesh {
    fn eq(&self, other: &Self) -> bool {
        self.mesh_index == other.mesh_index
            && self.variant == other.variant
            && self.render == other.render
            && same_geometry(&self.geometry, &other.geometry)
    }
}

#[cfg(test)]
#[path = "publication_tests.rs"]
mod tests;

/// Shared local paint on a scene plane; neither a child World nor a Surface component.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotPublishedPlane {
    /// Stable local plane identity.
    pub part: u32,
    /// Plane-local content to entity-local physical mapping.
    pub model: [f32; 16],
    /// Selected view orientation, applied by RenderService after composition.
    pub facing: PlotPlaneFacing,
    /// View-local arrangement of immutable paint.
    pub layout: PlotPlaneLayout,
    /// Selected-view position; never changes local paint or source-row identity.
    pub placement: PlotPlanePlacement,
    /// Plane-local clip.
    pub clip: [f32; 4],
    /// Actual glyph/panel paint bounds after font preparation, in plane-local units.
    pub bounds: Option<[f32; 4]>,
    /// Ordinary prepared primitive paint.
    pub primitives: Arc<[crate::systems::canvas::CanvasPrimitive]>,
}

/// Completed immutable Plot output retained with its World publication.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlotPublication {
    /// Entity/component ordered derived chart inputs.
    pub charts: Vec<PlotPublishedChart>,
}

impl PlotSystem {
    pub(super) fn publish(
        &self,
        world: &crate::WorldContext<'_>,
        output: &mut crate::host::WorldOutputBuilder<'_>,
    ) -> Result<(), crate::ErrorReason> {
        #[cfg(feature = "instrumentation")]
        let _trace = crate::profiling::CpuTraceScope::new("PlotSystem.publish");
        use crate::systems::render::{PbrMaterial, PublishedRenderItem, RenderItem, UnlitMaterial};
        output.update_chunk::<PlotPublication>(Self::ID, |publication, output| {
            let charts = &mut publication.charts;
            let mut count = 0;
            let mut presentation = crate::systems::hierarchy::PresentationEligibility::default();
            for chart in self
                .state
                .visible_members
                .iter()
                .filter_map(|&index| self.state.charts.get(&self.state.members[index].key))
            {
                if !presentation.open(world.world, chart.target.entity) {
                    continue;
                }
                for resource in chart
                    .canvas
                    .iter()
                    .chain(
                        chart
                            .planes
                            .iter()
                            .flat_map(|plane| plane.primitives.iter()),
                    )
                    .filter_map(|primitive| primitive.resource())
                {
                    output.retain(resource);
                }
                let model = if chart.geometry.meshes.is_empty() && chart.planes.is_empty() {
                    [
                        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0,
                        1.0,
                    ]
                } else {
                    match world.world_matrix(chart.target.entity) {
                        Ok(model) => model,
                        Err(_) => continue,
                    }
                };
                let normal = crate::systems::geometry::GeometryShapeTransform::from_matrix(model)?
                    .render_normal_matrix();
                let transform = world
                    .world
                    .components
                    .transform(chart.target.entity.index() as usize)
                    .copied()
                    .unwrap_or_default();
                let has_custom = world.custom_material(chart.target.entity).is_some();
                if charts.len() == count {
                    charts.push(PlotPublishedChart {
                        target: chart.target,
                        geometry: chart.geometry.clone(),
                        model,
                        meshes: Vec::new(),
                        planes: chart.planes.clone(),
                        callout_paint: None,
                        axis_paint: None,
                    });
                }
                let published = &mut charts[count];
                published.target = chart.target;
                published.geometry = chart.geometry.clone();
                published.model = model;
                published.planes = chart.planes.clone();
                let mut mesh_count = 0;
                for (mesh_index, mesh) in chart.geometry.meshes.iter().enumerate() {
                    let variants: &[PlotMeshVariant] = if has_custom && mesh.material.is_some() {
                        &[PlotMeshVariant::Data, PlotMeshVariant::Decoration]
                    } else {
                        &[PlotMeshVariant::Default]
                    };
                    for &variant in variants {
                        if match (variant, &mesh.material) {
                            (PlotMeshVariant::Data, Some(material)) => {
                                material.data_indices.is_empty()
                            }
                            (PlotMeshVariant::Decoration, Some(material)) => {
                                material.decoration_indices.is_empty()
                            }
                            _ => false,
                        } {
                            continue;
                        }
                        let mut prepared = PlotPublishedMesh {
                            render: PublishedRenderItem {
                                item: RenderItem {
                                    particle: None,
                                    solid_fallback: false,
                                    custom_material: variant == PlotMeshVariant::Data,
                                    normals: variant == PlotMeshVariant::Data
                                        || !mesh.normals.is_empty(),
                                    texture_weights: false,
                                    skinned: false,
                                    entity: chart.target.entity,
                                    transform,
                                    model,
                                    normal,
                                    material: UnlitMaterial {
                                        r: mesh.color[0],
                                        g: mesh.color[1],
                                        b: mesh.color[2],
                                    },
                                    pbr: (!mesh.normals.is_empty()).then_some(PbrMaterial {
                                        r: mesh.color[0],
                                        g: mesh.color[1],
                                        b: mesh.color[2],
                                        metallic: 0.0,
                                        roughness: 0.6,
                                        receive_shadows: false,
                                        cast_shadows: false,
                                    }),
                                    mesh: crate::MeshKey {
                                        asset: 0,
                                        variant: mesh.part,
                                    },
                                    pose: None,
                                    texture: None,
                                },
                                incarnation: chart.target.incarnation,
                                custom: None,
                                palette: None,
                            },
                            geometry: chart.geometry.clone(),
                            mesh_index,
                            variant,
                        };
                        if mesh_count < published.meshes.len() {
                            prepared.render.custom =
                                published.meshes[mesh_count].render.custom.take();
                        }
                        if variant == PlotMeshVariant::Data {
                            crate::systems::render::publish_custom_material(
                                world,
                                chart.target.entity,
                                output,
                                &mut prepared.render.custom,
                            );
                        } else {
                            prepared.render.custom = None;
                        }
                        if mesh_count == published.meshes.len() {
                            published.meshes.push(prepared);
                        } else {
                            published.meshes[mesh_count] = prepared;
                        }
                        mesh_count += 1;
                    }
                }
                published.meshes.truncate(mesh_count);

                for (component, slot) in [
                    (
                        crate::ComponentValue::PLOT_CALLOUT_PAINT,
                        &mut published.callout_paint,
                    ),
                    (
                        crate::ComponentValue::PLOT_AXIS_PAINT,
                        &mut published.axis_paint,
                    ),
                ] {
                    let instance =
                        super::paint::paint_target(world.world, chart.target.entity, component)
                            .and_then(|target| {
                                crate::systems::canvas::update::paint_instance(
                                    world.world,
                                    world.asset_resources(),
                                    target,
                                    slot.as_ref(),
                                )
                            });
                    if let Some(shader) = instance.as_ref().and_then(|paint| paint.shader) {
                        output.retain(shader);
                    }
                    *slot = instance;
                }
                count += 1;
            }
            charts.truncate(count);
            Ok(())
        })
    }
}
