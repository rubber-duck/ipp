//! The composed query and keyboard traversal are bounded by the composition
//! they read, not by a fixed whole-view work budget.

use crate::components::{Camera, GuiCheckbox, PickingGeometry, Transform};
use crate::services::gui_input::query::{GuiPickingBlocker, GuiQueryUnavailable, GuiQueryWorlds};
use crate::services::gui_input::router::*;
use crate::services::gui_input::routing_test_support::*;
use crate::services::gui_input::test_support::*;
use crate::systems::geometry::{GeometryDefinition, GeometryShape};
use crate::{
    Command, ComponentValue, EntityId, EntityPlacementRef, EntityRef, HostRuntime, WorldRef,
};

/// The former fixed budget for one whole composed view.
const FORMER_WORK_LIMIT: usize = 16_384;

#[test]
fn a_world_reached_twice_fails_the_walk_instead_of_looping() {
    let (mut host, _) = host();
    let (first, second) = (world(&mut host), world(&mut host));
    let mut worlds = GuiQueryWorlds::default();
    assert_eq!(worlds.enter(first), Ok(()));
    assert_eq!(worlds.enter(second), Ok(()));
    assert_eq!(worlds.enter(first), Err(GuiQueryUnavailable::RepeatedWorld));
}

fn picking_box(center: [f32; 3], half: f64) -> Vec<ComponentValue> {
    vec![
        ComponentValue::Transform(Transform {
            x: center[0],
            y: center[1],
            z: center[2],
            ..Default::default()
        }),
        ComponentValue::PickingGeometry(PickingGeometry {
            geometry: GeometryDefinition::from(GeometryShape::Box {
                min: [-half; 3],
                max: [half; 3],
            })
            .encode()
            .unwrap(),
            ..Default::default()
        }),
    ]
}

/// Queue `count` entities in one batch, each from `values(index)`, placed
/// under `parent` when given.
fn queue_many(
    host: &mut HostRuntime,
    world: WorldRef,
    count: usize,
    parent: Option<EntityId>,
    values: impl Fn(usize) -> Vec<ComponentValue>,
) {
    let mut commands = Vec::new();
    for index in 0..count {
        let alias = EntityRef::Alias(index as u32 + 1);
        commands.push(Command::Create {
            alias: index as u32 + 1,
            metadata: Default::default(),
            adopt: false,
        });
        commands.extend(
            values(index)
                .into_iter()
                .map(|value| Command::insert_value(alias.clone(), value)),
        );
        if let Some(parent) = parent {
            commands.push(Command::PlaceEntity {
                entity: alias,
                placement: EntityPlacementRef {
                    parent: Some(EntityRef::Handle(parent)),
                    before: None,
                },
            });
        }
    }
    queue_edits(host, world, commands);
}

fn created(frame: &mut crate::HostFrameReport, world: WorldRef, expected: usize) -> Vec<EntityId> {
    let report = frame.worlds.remove(&world.id()).unwrap().unwrap();
    let [outcome] = report.outcomes.as_slice() else {
        panic!("expected one setup batch");
    };
    let ids = outcome.result.as_ref().unwrap();
    assert_eq!(ids.len(), expected);
    ids.iter().map(|&(_, entity)| entity).collect()
}

/// A tall first checkbox, then thin ones, all within the Canvas extent.
fn queue_controls(host: &mut HostRuntime, child: WorldRef, column: EntityId, count: usize) {
    queue_many(host, child, count, Some(column), |index| {
        vec![
            ComponentValue::GuiCheckbox(GuiCheckbox::default()),
            sized(
                0,
                4.0,
                if index == 0 {
                    0.5
                } else {
                    0.005
                },
            ),
        ]
    });
}

#[test]
fn pointer_routing_and_tab_traversal_scale_past_the_former_whole_view_budget() {
    const PANELS: usize = 16;
    const CONTROLS: usize = 500;
    const GEOMETRY: usize = FORMER_WORK_LIMIT + 116;
    let (mut host, _) = host();
    let scene = scene_world(&mut host);
    let root = camera_root(&mut host, scene, Camera::default());

    // The nearest panel faces the camera on its axis; the rest sit behind it.
    let columns: Vec<_> = (0..PANELS)
        .map(|index| {
            let placement = if index == 0 {
                at(0.0, 0.0, 1.0)
            } else {
                at(index as f32 * 5.0 - 40.0, 0.0, -5.0)
            };
            let child = world(&mut host);
            let (output, column) = canvas_root(&mut host, child, 4.0, 3.0);
            let anchor = attach(&mut host, scene, output, [4.0, 3.0], placement);
            (output, anchor, column)
        })
        .collect();
    // The former traversal spent a unit per control record, per hit record
    // and per collected control, so this view alone exceeded the budget.
    const _: () = assert!(PANELS * CONTROLS * 3 > FORMER_WORK_LIMIT);

    // Each canvas_root and attach advances the whole Host. Populate all
    // panels and the picking geometry together after those setup frames.
    for &(output, _, column) in &columns {
        queue_controls(&mut host, output.world(), column, CONTROLS);
    }
    queue_many(&mut host, scene, GEOMETRY + 1, None, |index| {
        if index == GEOMETRY {
            // One explicit blocker in front of the nearest panel's lower half.
            picking_box([0.0, -0.5, 5.0], 0.2)
        } else {
            // Unmarked boxes off every ray exceed the former budget on their own.
            picking_box([1000.0 + index as f32, 0.0, 0.0], 0.1)
        }
    });

    let mut frame = host.frame(0.0).unwrap();
    let blocker = created(&mut frame, scene, GEOMETRY + 1).pop().unwrap();
    let panels: Vec<_> = columns
        .into_iter()
        .map(|(output, anchor, _)| Panel {
            output,
            anchor,
            controls: created(&mut frame, output.world(), CONTROLS),
        })
        .collect();

    let mut rig = Rig::new(host, root, viewport(800, 800));
    let blocked = [0.5, 0.620_71];
    let identity = rig
        .host
        .pick_view(rig.query(), blocked, false)
        .unwrap()
        .1
        .unwrap()
        .identity;
    assert_eq!(identity.entity, blocker);
    rig.blockers = vec![GuiPickingBlocker {
        world: identity.world,
        entity: blocker,
        incarnation: identity.incarnation,
    }];
    rig.rebind();

    // The first control spans panel rows 0..0.5, world y 1.0..1.5 at z = 1,
    // nine metres from the camera: y 1.25 is normalized
    // (1 - 1.25 / (9 * tan 22.5 deg)) / 2.
    let first = [0.5, 0.332_4];
    rig.send(press(1, first));
    rig.send(release(1, first));
    let nearest = &panels[0];
    assert_eq!(
        rig.value(nearest.world(), nearest.controls[0]),
        GuiTestValue::Bool(true)
    );
    // The explicit blocker still occludes the panel behind it.
    assert_eq!(rig.send(press(2, blocked)), GuiRoutingDisposition::Blocked);

    // Tab enters the nearest panel; BackTab from there wraps to the last
    // control of the last panel, across every control in the view.
    rig.send(key(GuiPhysicalKey::Escape));
    assert_eq!(
        rig.send(key(GuiPhysicalKey::Tab)),
        GuiRoutingDisposition::Routed {
            target: rig.snapshot(nearest.world(), nearest.controls[0]).target
        }
    );
    let last = panels
        .iter()
        .map(|panel| (panel.world(), *panel.controls.last().unwrap()))
        .collect::<Vec<_>>();
    let GuiRoutingDisposition::Routed {
        target,
    } = rig.send(key(GuiPhysicalKey::BackTab))
    else {
        panic!("BackTab must route");
    };
    assert!(last.contains(&(target.world, target.entity)));
    assert!(rig.rejected().is_empty(), "{:?}", rig.rejected());
    rig.finish();
}
