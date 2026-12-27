//! Ordered removal on a real Host, decoded mesh and completed GLES frames.

use std::path::Path;

use ipp_core::{
    Command, ComponentValue, EntityId, EntityRef, HostRuntime, WorldId,
    components::{MeshInstance, Transform, UnlitMaterial},
};
use ipp_render_gl::{RenderDevice, RenderService};

use super::world::{HEIGHT, WIDTH, coverage, save};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SOURCE: &str = "fixture:///ordered-removal.mesh";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Removal {
    Entity,
    Mesh,
}

pub fn run<D: RenderDevice>(
    renderer: &mut RenderService<D>,
    fixture: &[u8],
    mut capture: impl FnMut() -> Result<Vec<u8>>,
    output: &Path,
) -> Result<()> {
    for (name, removal) in [("entity", Removal::Entity), ("component", Removal::Mesh)] {
        let mut host = HostRuntime::new();
        super::task_scheduler::SmokeAssetTasks::for_host(&mut host);
        renderer.install(&mut host)?;
        let (world, target) = scene(&mut host)?;
        let (peer, _) = scene(&mut host)?;
        load(renderer, &mut host, [world, peer], fixture)?;
        assert_eq!(
            super::world::render_host_frame(renderer, &mut host, world, WIDTH, HEIGHT)?.draw_calls,
            1
        );
        let visible = capture()?;
        save(output, &format!("removal-{name}-visible"), &visible)?;
        assert!(coverage(&visible).0 > 1000);
        assert_eq!(
            super::world::render_host_frame(renderer, &mut host, peer, WIDTH, HEIGHT)?.draw_calls,
            1
        );
        let peer_before = capture()?;
        save(output, &format!("removal-{name}-peer-before"), &peer_before)?;

        let entity = EntityRef::Handle(target);
        let command = match removal {
            Removal::Entity => Command::Delete {
                entity,
            },
            Removal::Mesh => Command::RemoveComponent {
                entity,
                component: ComponentValue::MESH_INSTANCE,
            },
        };
        super::world::apply(&mut host.world_mut(world).unwrap(), vec![command])?;

        let remaining = host.world_mut(world).unwrap().inspect(target);
        let bounds_remain = remaining.is_some_and(|snapshot| {
            snapshot
                .components
                .iter()
                .any(|value| matches!(value, ComponentValue::BoundingGeometry(_)))
        });
        assert_eq!(
            bounds_remain,
            removal == Removal::Mesh,
            "required BoundingGeometry stays after its MeshInstance dependent is removed"
        );
        assert!(
            host.world_mut(world).unwrap().render_items().is_empty(),
            "prepared rows must be rebuilt after cleanup"
        );
        assert_eq!(
            super::world::render_host_frame(renderer, &mut host, world, WIDTH, HEIGHT)?.draw_calls,
            0
        );
        let removed = capture()?;
        save(output, &format!("removal-{name}-removed"), &removed)?;
        assert_eq!(
            coverage(&removed).0,
            0,
            "the very next presentation must show the removal"
        );
        assert_eq!(
            super::world::render_host_frame(renderer, &mut host, peer, WIDTH, HEIGHT)?.draw_calls,
            1
        );
        let peer_after = capture()?;
        save(output, &format!("removal-{name}-peer-after"), &peer_after)?;
        assert_eq!(
            peer_before, peer_after,
            "shared mesh and peer World survive cleanup"
        );
        assert!(host.destroy_world(world));
        assert!(host.destroy_world(peer));
        host.flush_resource_lifecycle();
        renderer.prepare(&mut host, None)?;
    }
    Ok(())
}

fn scene(host: &mut HostRuntime) -> Result<(WorldId, EntityId)> {
    let mut world = super::world::fixture_world(host)?;
    super::world::apply(
        &mut world,
        vec![
            Command::Create {
                alias: 1,
                metadata: Default::default(),
                adopt: false,
            },
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::Transform(Transform::default()),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::MeshInstance(MeshInstance {
                    source: SOURCE.into(),
                    variant: 0,
                }),
            ),
            Command::insert_value(
                EntityRef::Alias(1),
                ComponentValue::UnlitMaterial(UnlitMaterial::default()),
            ),
        ],
    )?;
    let target = world
        .entities()
        .into_iter()
        .find(|entity| {
            entity
                .components
                .iter()
                .any(|value| matches!(value, ComponentValue::MeshInstance(_)))
        })
        .unwrap()
        .id;
    Ok((world.id(), target))
}

fn load<D: RenderDevice>(
    renderer: &mut RenderService<D>,
    host: &mut HostRuntime,
    worlds: [WorldId; 2],
    fixture: &[u8],
) -> Result<()> {
    for _ in 0..128 {
        for world in worlds {
            super::world::render_host_frame(renderer, host, world, WIDTH, HEIGHT)?;
        }
        for request in host.take_resource_requests() {
            assert_eq!(request.kind, ipp_core::AssetResourceKind::Mesh);
            host.complete_resource(request.id, Ok(fixture.to_vec()))?;
        }
        if worlds
            .iter()
            .all(|world| host.world_mut(*world).unwrap().render_items().len() == 1)
        {
            return Ok(());
        }
    }
    Err("ordered-removal cube did not become ready".into())
}
