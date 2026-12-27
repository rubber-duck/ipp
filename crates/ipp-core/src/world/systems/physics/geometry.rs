use crate::ErrorReason;
use rapier3d::{parry::utils::Array2, prelude::*};
use serde::Deserialize;

type V = [f32; 3];

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Geometry {
    Custom {
        name: String,
        parameters: serde_json::Value,
    },
    Ball {
        radius: f32,
    },
    Cuboid {
        half: V,
        #[serde(default)]
        border: f32,
    },
    Cylinder {
        half_height: f32,
        radius: f32,
        #[serde(default)]
        border: f32,
    },
    Cone {
        half_height: f32,
        radius: f32,
        #[serde(default)]
        border: f32,
    },
    Capsule {
        a: V,
        b: V,
        radius: f32,
    },
    Halfspace {
        normal: V,
    },
    Segment {
        a: V,
        b: V,
    },
    Triangle {
        a: V,
        b: V,
        c: V,
        #[serde(default)]
        border: f32,
    },
    Convex {
        vertices: Vec<V>,
        #[serde(default)]
        border: f32,
    },
    ConvexDecomposition {
        vertices: Vec<V>,
        triangles: Vec<[u32; 3]>,
        resolution: Option<u32>,
        #[serde(rename = "maxHulls")]
        max_hulls: Option<u32>,
    },
    VoxelizedMesh {
        vertices: Vec<V>,
        triangles: Vec<[u32; 3]>,
        size: f32,
        #[serde(default, rename = "surfaceOnly")]
        surface_only: bool,
        #[serde(default, rename = "detectCavities")]
        detect_cavities: bool,
    },
    Trimesh {
        #[serde(default)]
        flags: u16,
        vertices: Vec<V>,
        triangles: Vec<[u32; 3]>,
    },
    Polyline {
        #[serde(default)]
        flags: u8,
        vertices: Vec<V>,
        segments: Vec<[u32; 2]>,
    },
    Heightfield {
        #[serde(default)]
        flags: u8,
        rows: usize,
        columns: usize,
        heights: Vec<f32>,
        scale: V,
    },
    Voxels {
        size: V,
        cells: Vec<[i32; 3]>,
    },
    Compound {
        parts: Vec<Part>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    #[serde(default)]
    position: V,
    #[serde(default = "identity")]
    rotation: [f32; 4],
    shape: Geometry,
}

pub(super) fn identity() -> [f32; 4] {
    [0., 0., 0., 1.]
}

pub(super) fn require(ok: bool) -> Result<(), ErrorReason> {
    if ok {
        Ok(())
    } else {
        Err(ErrorReason::InvalidValue)
    }
}

pub(super) fn vector(v: V) -> Result<Vector, ErrorReason> {
    let v = Vector::from_array(v);
    require(v.length_squared().is_finite())?;
    Ok(v)
}

pub(super) fn pose(position: V, rotation: [f32; 4]) -> Result<Pose, ErrorReason> {
    let q = Rotation::from_array(rotation);
    require(q.is_finite() && (q.length_squared() - 1.).abs() < 0.001)?;
    Ok(Pose::from_parts(vector(position)?, q.normalize()))
}

pub(super) fn points(values: Vec<V>) -> Result<Vec<Vector>, ErrorReason> {
    values.into_iter().map(vector).collect()
}

pub(super) fn indexed<const N: usize>(indices: &[[u32; N]], count: usize) -> bool {
    !indices.is_empty()
        && indices.iter().all(|row| {
            row.iter()
                .enumerate()
                .all(|(i, v)| (*v as usize) < count && !row[..i].contains(v))
        })
}

impl Geometry {
    pub(super) fn build(
        self,
        extensions: &super::PhysicsExtensions,
    ) -> Result<SharedShape, ErrorReason> {
        use Geometry::*;
        let shape = match self {
            Custom {
                name,
                parameters,
            } => extensions.shape(&name, &parameters)?,
            Ball {
                radius,
            } => {
                require(radius.is_finite() && radius > 0.)?;
                SharedShape::ball(radius)
            }
            Cuboid {
                half,
                border,
            } => {
                let v = vector(half)?;
                require(v.min_element() > 0. && border.is_finite() && border >= 0.)?;
                if border > 0. {
                    SharedShape::round_cuboid(v.x, v.y, v.z, border)
                } else {
                    SharedShape::cuboid(v.x, v.y, v.z)
                }
            }
            Cylinder {
                half_height,
                radius,
                border,
            }
            | Cone {
                half_height,
                radius,
                border,
            } => {
                require(
                    [half_height, radius, border].iter().all(|v| v.is_finite())
                        && half_height > 0.
                        && radius > 0.
                        && border >= 0.,
                )?;
                match (matches!(self, Cylinder { .. }), border > 0.) {
                    (true, true) => SharedShape::round_cylinder(half_height, radius, border),
                    (true, false) => SharedShape::cylinder(half_height, radius),
                    (false, true) => SharedShape::round_cone(half_height, radius, border),
                    (false, false) => SharedShape::cone(half_height, radius),
                }
            }
            Capsule {
                a,
                b,
                radius,
            } => {
                require(radius.is_finite() && radius > 0.)?;
                SharedShape::capsule(vector(a)?, vector(b)?, radius)
            }
            Halfspace {
                normal,
            } => {
                let v = vector(normal)?
                    .try_normalize()
                    .ok_or(ErrorReason::InvalidValue)?;
                SharedShape::halfspace(v)
            }
            Segment {
                a,
                b,
            } => {
                require(a != b)?;
                SharedShape::segment(vector(a)?, vector(b)?)
            }
            Triangle {
                a,
                b,
                c,
                border,
            } => {
                let (a, b, c) = (vector(a)?, vector(b)?, vector(c)?);
                require(
                    (b - a).cross(c - a).try_normalize().is_some()
                        && border.is_finite()
                        && border >= 0.,
                )?;
                if border > 0. {
                    SharedShape::round_triangle(a, b, c, border)
                } else {
                    SharedShape::triangle(a, b, c)
                }
            }
            Convex {
                vertices,
                border,
            } => {
                let p = points(vertices)?;
                require(p.len() >= 4 && border.is_finite() && border >= 0.)?;
                let hull = if border > 0. {
                    SharedShape::round_convex_hull(&p, border)
                } else {
                    SharedShape::convex_hull(&p)
                };
                hull.ok_or(ErrorReason::InvalidValue)?
            }
            ConvexDecomposition {
                vertices,
                triangles,
                resolution,
                max_hulls,
            } => {
                use rapier3d::parry::transformation::vhacd::VHACDParameters;
                require(indexed(&triangles, vertices.len()))?;
                let vertices = points(vertices)?;
                let mut params = VHACDParameters::default();
                if let Some(v) = resolution {
                    require((4..=128).contains(&v))?;
                    params.resolution = v;
                }
                if let Some(v) = max_hulls {
                    require((1..=256).contains(&v))?;
                    params.max_convex_hulls = v;
                }
                require(SharedShape::convex_hull(&vertices).is_some())?;
                SharedShape::convex_decomposition_with_params(&vertices, &triangles, &params)
            }
            VoxelizedMesh {
                vertices,
                triangles,
                size,
                surface_only,
                detect_cavities,
            } => {
                use rapier3d::parry::transformation::voxelization::FillMode;
                require(indexed(&triangles, vertices.len()) && size.is_finite() && size > 0.)?;
                let p = points(vertices)?;
                let bounds = Aabb::from_points(p.iter().copied());
                let dims = (bounds.maxs - bounds.mins) / size;
                require(
                    dims.is_finite()
                        && dims.max_element() <= 512.
                        && (dims.ceil() + Vector::splat(3.)).element_product() <= 2_000_000.,
                )?;
                SharedShape::voxelized_mesh(
                    &p,
                    &triangles,
                    size,
                    if surface_only {
                        FillMode::SurfaceOnly
                    } else {
                        FillMode::FloodFill {
                            detect_cavities,
                        }
                    },
                )
            }
            Trimesh {
                flags,
                vertices,
                triangles,
            } => {
                require(indexed(&triangles, vertices.len()))?;
                SharedShape::trimesh_with_flags(
                    points(vertices)?,
                    triangles,
                    TriMeshFlags::from_bits(flags).ok_or(ErrorReason::InvalidValue)?,
                )
                .map_err(|_| ErrorReason::InvalidValue)?
            }
            Polyline {
                flags,
                vertices,
                segments,
            } => {
                require(indexed(&segments, vertices.len()))?;
                SharedShape::new(rapier3d::parry::shape::Polyline::with_flags(
                    points(vertices)?,
                    Some(segments),
                    rapier3d::parry::shape::PolylineFlags::from_bits(flags)
                        .ok_or(ErrorReason::InvalidValue)?,
                ))
            }
            Heightfield {
                flags,
                rows,
                columns,
                heights,
                scale,
            } => {
                let scale = vector(scale)?;
                require(
                    rows >= 2
                        && columns >= 2
                        && rows.checked_mul(columns) == Some(heights.len())
                        && heights.iter().all(|v| v.is_finite())
                        && scale.min_element() > 0.,
                )?;
                SharedShape::heightfield_with_flags(
                    Array2::new(rows, columns, heights),
                    scale,
                    HeightFieldFlags::from_bits(flags).ok_or(ErrorReason::InvalidValue)?,
                )
            }
            Voxels {
                size,
                cells,
            } => {
                let size = vector(size)?;
                require(
                    size.min_element() > 0.
                        && !cells.is_empty()
                        && cells
                            .iter()
                            .flatten()
                            .all(|v| v.unsigned_abs() < i32::MAX as u32 / 2),
                )?;
                let cells: Vec<_> = cells.into_iter().map(IVector::from_array).collect();
                SharedShape::voxels(size, &cells)
            }
            Compound {
                parts,
            } => {
                require(!parts.is_empty())?;
                let mut shapes = Vec::with_capacity(parts.len());
                for part in parts {
                    let shape = part.shape.build(extensions)?;
                    require(shape.as_composite_shape().is_none())?;
                    shapes.push((pose(part.position, part.rotation)?, shape));
                }
                SharedShape::compound(shapes)
            }
        };
        Ok(shape)
    }
}

pub(super) fn shape(
    declaration: &str,
    extensions: &super::PhysicsExtensions,
) -> Result<SharedShape, ErrorReason> {
    serde_json::from_str::<Geometry>(declaration)
        .map_err(|_| ErrorReason::InvalidValue)?
        .build(extensions)
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;
