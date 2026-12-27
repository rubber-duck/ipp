//! Independent queries in a batch share the last completed Rapier broad phase.
use super::{
    PhysicsSystem,
    geometry::{self, Geometry},
};
use crate::{EntityId, ErrorReason};
use rapier3d::{parry::query::ShapeCastOptions, prelude::*};
use serde::Deserialize;

/// Maximum independent operations accepted in one completed-frame query.
pub const MAX_PHYSICS_QUERIES: usize = 32;

/// Maximum intersections returned by one overlap operation.
pub const MAX_PHYSICS_QUERY_HITS: usize = 32;

/// One scene-query hit. Surface point and normal are present when defined by the operation.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicsQueryHit {
    /// Surface feature kind (0 unknown, 1 vertex, 2 edge, 3 face) and index.
    pub feature: (u8, u32),
    /// Same-World collider entity, including its generation.
    pub collider: EntityId,
    /// World-space distance for a projection, ray or sweep.
    pub distance: f32,
    /// Seconds from the start pose for a nonlinear sweep.
    pub time_of_impact: Option<f32>,
    /// Surface position for a ray, projection or sweep.
    pub point: Option<[f32; 3]>,
    /// World-space surface normal for rays and sweeps.
    pub normal: Option<[f32; 3]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    op: Operation,
    #[serde(default)]
    exclude_sensors: bool,
    #[serde(default)]
    exclude_solids: bool,
    exclude_body: Option<String>,
    exclude_collider: Option<String>,
    #[serde(default)]
    only: Vec<String>,
    predicate: Option<Predicate>,
    body_type: Option<BodyFilter>,
    #[serde(default = "stop_on_contact")]
    solid: bool,
    #[serde(default)]
    groups_or: bool,

    membership: Option<u32>,
    filter: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Predicate {
    name: String,
    parameters: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum BodyFilter {
    Dynamic,
    Fixed,
    Kinematic,
}

fn feature(id: FeatureId) -> (u8, u32) {
    match id {
        FeatureId::Vertex(i) => (1, i),
        FeatureId::Edge(i) => (2, i),
        FeatureId::Face(i) => (3, i),
        FeatureId::Unknown => (0, 0),
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Operation {
    RayAll {
        origin: [f32; 3],
        direction: [f32; 3],
        distance: f32,
    },
    Point {
        point: [f32; 3],
    },
    Aabb {
        min: [f32; 3],
        max: [f32; 3],
    },
    ProjectFeature {
        point: [f32; 3],
        distance: f32,
    },
    Ray {
        origin: [f32; 3],
        direction: [f32; 3],
        distance: f32,
    },
    Project {
        point: [f32; 3],
        distance: f32,
    },
    Overlap {
        shape: Geometry,
        position: [f32; 3],
        #[serde(default = "geometry::identity")]
        rotation: [f32; 4],
    },
    #[serde(rename_all = "camelCase")]
    NonlinearSweep {
        shape: Geometry,
        position: [f32; 3],
        #[serde(default = "geometry::identity")]
        rotation: [f32; 4],
        #[serde(default)]
        local_center: [f32; 3],
        linear_velocity: [f32; 3],
        angular_velocity: [f32; 3],
        #[serde(default)]
        start_time: f32,
        end_time: f32,
        #[serde(default = "stop_on_contact")]
        stop_at_penetration: bool,
    },
    #[serde(rename_all = "camelCase")]
    Sweep {
        target_distance: Option<f32>,
        stop_at_penetration: Option<bool>,
        impact_geometry: Option<bool>,
        shape: Geometry,
        position: [f32; 3],
        #[serde(default = "geometry::identity")]
        rotation: [f32; 4],
        direction: [f32; 3],
        distance: f32,
    },
}

fn stop_on_contact() -> bool {
    true
}

fn direction(value: [f32; 3]) -> Result<Vector, ErrorReason> {
    geometry::vector(value)?
        .try_normalize()
        .ok_or(ErrorReason::InvalidValue)
}

fn distance(value: f32) -> Result<f32, ErrorReason> {
    geometry::require(value.is_finite() && value >= 0.)?;
    Ok(value)
}

impl Selection {
    fn run(
        self,
        world: &PhysicsWorld,
        extensions: &super::PhysicsExtensions,
    ) -> Result<Vec<PhysicsQueryHit>, ErrorReason> {
        let mut filter = QueryFilter::default().groups(InteractionGroups::new(
            Group::from_bits_retain(self.membership.unwrap_or(u32::MAX)),
            Group::from_bits_retain(self.filter.unwrap_or(u32::MAX)),
            if self.groups_or {
                InteractionTestMode::Or
            } else {
                InteractionTestMode::And
            },
        ));
        if self.exclude_sensors {
            filter = filter.exclude_sensors();
        }
        if self.exclude_solids {
            filter = filter.exclude_solids();
        }
        if let Some(kind) = self.body_type {
            filter.flags |= match kind {
                BodyFilter::Dynamic => QueryFilter::only_dynamic(),
                BodyFilter::Fixed => QueryFilter::only_fixed(),
                BodyFilter::Kinematic => QueryFilter::only_kinematic(),
            }
            .flags;
        }
        let exclude_body = self
            .exclude_body
            .as_deref()
            .map(super::actions::entity)
            .transpose()?;
        let exclude_collider = self
            .exclude_collider
            .as_deref()
            .map(super::actions::entity)
            .transpose()?;
        let only = self
            .only
            .iter()
            .map(|s| super::actions::entity(s))
            .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
        let owner = |c: &Collider| {
            let parent = c
                .parent()
                .and_then(|p| world.bodies.get(p))
                .map(|b| EntityId::from_bits(b.user_data as u64));
            let id = if c.user_data != 0 {
                Some(EntityId::from_bits(c.user_data as u64))
            } else {
                parent
            };
            (id, parent)
        };
        let program = self
            .predicate
            .map(|s| extensions.query_predicate(&s.name, &s.parameters))
            .transpose()?;
        let predicate = |h, c: &Collider| {
            let (id, parent) = owner(c);
            id.is_some_and(|v| {
                Some(v) != exclude_collider && (only.is_empty() || only.contains(&v))
            }) && (exclude_body.is_none() || exclude_body != parent)
                && program.as_ref().is_none_or(|p| p(world, h, c))
        };
        filter.predicate = Some(&predicate);
        let entity = |h: ColliderHandle| owner(&world.colliders[h]).0.expect("filtered collider");
        let empty = |h| PhysicsQueryHit {
            collider: entity(h),
            feature: (0, 0),
            distance: 0.,
            time_of_impact: None,
            point: None,
            normal: None,
        };
        let bounded = |iter: &mut dyn Iterator<Item = PhysicsQueryHit>| {
            let mut hits: Vec<_> = iter.take(MAX_PHYSICS_QUERY_HITS + 1).collect();
            if hits.len() > MAX_PHYSICS_QUERY_HITS {
                return Err(ErrorReason::Capacity);
            }
            hits.sort_by(|a, b| {
                a.distance
                    .total_cmp(&b.distance)
                    .then(a.collider.cmp(&b.collider))
            });
            Ok(hits)
        };
        let result = match self.op {
            Operation::RayAll {
                origin,
                direction: v,
                distance: d,
            } => {
                let ray = Ray::new(geometry::vector(origin)?, direction(v)?);
                return bounded(
                    &mut world
                        .intersect_ray(ray, distance(d)?, self.solid, filter)
                        .map(|(h, _, hit)| PhysicsQueryHit {
                            distance: hit.time_of_impact,
                            feature: feature(hit.feature),
                            point: Some(ray.point_at(hit.time_of_impact).to_array()),
                            normal: Some(hit.normal.to_array()),
                            ..empty(h)
                        }),
                );
            }
            Operation::Point {
                point,
            } => {
                return bounded(
                    &mut world
                        .intersect_point(geometry::vector(point)?, filter)
                        .map(|(h, _)| empty(h)),
                );
            }
            Operation::Aabb {
                min,
                max,
            } => {
                let (min, max) = (geometry::vector(min)?, geometry::vector(max)?);
                geometry::require(min.cmple(max).all())?;
                return bounded(
                    &mut world
                        .intersect_aabb_conservative(Aabb::new(min, max), filter)
                        .map(|(h, _)| empty(h)),
                );
            }
            Operation::ProjectFeature {
                point,
                distance: d,
            } => {
                let p = geometry::vector(point)?;
                world
                    .project_point_and_get_feature(p, filter, distance(d)?)
                    .map(|(h, hit, f)| PhysicsQueryHit {
                        feature: feature(f),
                        distance: (p - hit.point).length(),
                        point: Some(hit.point.to_array()),
                        ..empty(h)
                    })
            }
            Operation::Ray {
                origin,
                direction: v,
                distance: d,
            } => {
                let ray = Ray::new(geometry::vector(origin)?, direction(v)?);
                world
                    .cast_ray_and_get_normal(&ray, distance(d)?, self.solid, filter)
                    .map(|(h, hit)| PhysicsQueryHit {
                        collider: entity(h),
                        feature: feature(hit.feature),
                        time_of_impact: None,
                        distance: hit.time_of_impact,
                        point: Some(ray.point_at(hit.time_of_impact).to_array()),
                        normal: Some(hit.normal.to_array()),
                    })
            }
            Operation::Project {
                point,
                distance: d,
            } => {
                let point = geometry::vector(point)?;
                world
                    .project_point(point, distance(d)?, self.solid, filter)
                    .map(|(h, hit)| PhysicsQueryHit {
                        collider: entity(h),
                        feature: (0, 0),
                        time_of_impact: None,
                        distance: (point - hit.point).length(),
                        point: Some(hit.point.to_array()),
                        normal: None,
                    })
            }
            Operation::Sweep {
                target_distance,
                stop_at_penetration,
                impact_geometry,
                shape,
                position,
                rotation,
                direction: v,
                distance: d,
            } => {
                let shape = shape.build(extensions)?;
                world
                    .cast_shape(
                        &geometry::pose(position, rotation)?,
                        direction(v)?,
                        shape.as_ref(),
                        ShapeCastOptions {
                            max_time_of_impact: distance(d)?,
                            target_distance: distance(target_distance.unwrap_or(0.))?,
                            stop_at_penetration: stop_at_penetration.unwrap_or(true),
                            compute_impact_geometry_on_penetration: impact_geometry.unwrap_or(true),
                        },
                        filter,
                    )
                    .map(|(h, hit)| PhysicsQueryHit {
                        collider: entity(h),
                        feature: (0, 0),
                        time_of_impact: None,
                        distance: hit.time_of_impact,
                        point: Some(hit.witness1.to_array()),
                        normal: Some(hit.normal1.to_array()),
                    })
            }
            Operation::NonlinearSweep {
                shape,
                position,
                rotation,
                local_center,
                linear_velocity,
                angular_velocity,
                start_time,
                end_time,
                stop_at_penetration,
            } => {
                geometry::require(distance(start_time)? <= distance(end_time)?)?;
                let velocity = geometry::vector(linear_velocity)?;
                let motion = rapier3d::parry::query::NonlinearRigidMotion::new(
                    geometry::pose(position, rotation)?,
                    geometry::vector(local_center)?,
                    velocity,
                    geometry::vector(angular_velocity)?,
                );
                world
                    .cast_shape_nonlinear(
                        &motion,
                        shape.build(extensions)?.as_ref(),
                        start_time,
                        end_time,
                        stop_at_penetration,
                        filter,
                    )
                    .map(|(h, hit)| PhysicsQueryHit {
                        collider: entity(h),
                        feature: (0, 0),
                        distance: velocity.length() * hit.time_of_impact,
                        time_of_impact: Some(hit.time_of_impact),
                        point: Some(hit.witness1.to_array()),
                        normal: Some(hit.normal1.to_array()),
                    })
            }
            Operation::Overlap {
                shape,
                position,
                rotation,
            } => {
                let shape = shape.build(extensions)?;
                let mut hits = Vec::new();
                for (h, _) in world.intersect_shape(
                    geometry::pose(position, rotation)?,
                    shape.as_ref(),
                    filter,
                ) {
                    if hits.len() == MAX_PHYSICS_QUERY_HITS {
                        return Err(ErrorReason::Capacity);
                    }
                    hits.push(PhysicsQueryHit {
                        collider: entity(h),
                        feature: (0, 0),
                        time_of_impact: None,
                        distance: 0.,
                        point: None,
                        normal: None,
                    });
                }
                hits.sort_by_key(|h| h.collider);
                return Ok(hits);
            }
        };
        Ok(result.into_iter().collect())
    }
}

impl PhysicsSystem {
    /// Evaluate up to 32 filtered operations in request order against one World.
    pub fn query_batch(&self, description: &str) -> Result<Vec<Vec<PhysicsQueryHit>>, ErrorReason> {
        let batch: Vec<Selection> =
            serde_json::from_str(description).map_err(|_| ErrorReason::InvalidValue)?;
        geometry::require(!batch.is_empty() && batch.len() <= MAX_PHYSICS_QUERIES)?;
        let empty;
        let world = if let Some(sim) = &self.simulation {
            &sim.engine
        } else {
            empty = PhysicsWorld::default();
            &empty
        };
        batch
            .into_iter()
            .map(|op| op.run(world, &self.extensions))
            .collect()
    }
}
