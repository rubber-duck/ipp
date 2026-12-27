//! Exact convex solid between two parallel, scaled and translated polygon profiles.
use super::{
    extensions::parameters,
    geometry::{require, vector},
};
use crate::ErrorReason;
use rapier3d::{
    parry::{
        bounding_volume::{Aabb, BoundingSphere},
        query::{PointProjection, PointQuery, RayCast, RayIntersection},
        shape::{
            ConvexPolyhedron, PolygonalFeatureMap, ShapeType, SubShapeId, SupportMap, TypedShape,
        },
    },
    prelude::*,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Prism {
    profile: Vec<[f32; 2]>,
    height: f32,
    #[serde(default = "unit")]
    top_scale: f32,
    #[serde(default)]
    top_offset: [f32; 2],
}

fn unit() -> f32 {
    1.
}

pub(super) fn tapered_prism(value: &serde_json::Value) -> Result<SharedShape, ErrorReason> {
    let spec: Prism = parameters(value)?;
    require(
        (3..=256).contains(&spec.profile.len())
            && spec.height.is_finite()
            && spec.height > 0.
            && spec.top_scale.is_finite()
            && spec.top_scale > 0.,
    )?;
    let mut points = Vec::with_capacity(2 * spec.profile.len());
    for [x, z] in spec.profile {
        points.push(vector([x, -0.5 * spec.height, z])?);
        points.push(vector([
            x * spec.top_scale + spec.top_offset[0],
            0.5 * spec.height,
            z * spec.top_scale + spec.top_offset[1],
        ])?);
    }
    let hull = ConvexPolyhedron::from_convex_hull(&points).ok_or(ErrorReason::InvalidGeometry)?;
    let mass = hull.mass_properties(1.).mass();
    require(mass.is_finite() && mass > 0.)?;
    Ok(SharedShape::new(TaperedPrism(hull)))
}

#[derive(Clone, Debug)]
struct TaperedPrism(ConvexPolyhedron);

impl RayCast for TaperedPrism {
    fn cast_local_ray_and_get_normal(
        &self,
        ray: &Ray,
        max: f32,
        solid: bool,
    ) -> Option<RayIntersection> {
        self.0.cast_local_ray_and_get_normal(ray, max, solid)
    }
}

impl PointQuery for TaperedPrism {
    fn project_local_point(&self, point: Vector, solid: bool) -> PointProjection {
        self.0.project_local_point(point, solid)
    }

    fn project_local_point_and_get_feature(&self, point: Vector) -> (PointProjection, FeatureId) {
        self.0.project_local_point_and_get_feature(point)
    }
}

impl Shape for TaperedPrism {
    fn clone_dyn(&self) -> Box<dyn Shape> {
        Box::new(self.clone())
    }

    fn scale_dyn(&self, scale: Vector, _: u32) -> Option<Box<dyn Shape>> {
        Some(Box::new(Self(self.0.clone().scaled(scale)?)))
    }

    fn compute_local_aabb(&self) -> Aabb {
        self.0.local_aabb()
    }

    fn compute_local_bounding_sphere(&self) -> BoundingSphere {
        self.0.local_bounding_sphere()
    }

    fn mass_properties(&self, density: f32) -> MassProperties {
        self.0.mass_properties(density)
    }

    fn shape_type(&self) -> ShapeType {
        ShapeType::Custom
    }

    fn as_typed_shape(&self) -> TypedShape<'_> {
        TypedShape::Custom(self)
    }

    fn is_convex(&self) -> bool {
        true
    }

    fn ccd_thickness(&self) -> f32 {
        self.0.ccd_thickness()
    }

    fn ccd_angular_thickness(&self) -> f32 {
        self.0.ccd_angular_thickness()
    }

    fn as_support_map(&self) -> Option<&dyn SupportMap> {
        Some(&self.0)
    }

    fn as_polygonal_feature_map(&self) -> Option<(&dyn PolygonalFeatureMap, f32)> {
        Some((&self.0, 0.))
    }

    fn feature_normal_at_point(
        &self,
        part: SubShapeId,
        feature: FeatureId,
        point: Vector,
    ) -> Option<Vector> {
        self.0.feature_normal_at_point(part, feature, point)
    }
}
