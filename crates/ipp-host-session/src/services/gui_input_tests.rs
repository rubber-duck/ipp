use super::*;
use ipp_core::components::{GuiButton, GuiLayout};
use ipp_core::services::gui_input::router::GuiPhysicalInput;
use ipp_core::{EntityPlacementRef, WorldRef};
use ipp_protocol::host::gui_input::{GuiPhysicalRequest, GuiPhysicalResponse};

fn ordinary() -> (crate::Host<Platform>, PresentationView, WorldRef) {
    canvas_with(ComponentValue::GuiButton(GuiButton::default()))
}

fn canvas_with(
    control_component: ComponentValue,
) -> (crate::Host<Platform>, PresentationView, WorldRef) {
    let (host, _, _, _) = connected_surface();
    canvas_on(host, control_component)
}

fn canvas_on(
    mut host: crate::Host<Platform>,
    control_component: ComponentValue,
) -> (crate::Host<Platform>, PresentationView, WorldRef) {
    let world = host
        .runtime
        .create_world(
            Default::default(),
            &[
                ipp_core::systems::canvas::CanvasSystem::ID,
                ipp_core::systems::gui::GuiSystem::ID,
                ipp_core::systems::gui::GuiLayoutSystem::ID,
            ],
        )
        .unwrap();
    let reference = host.runtime.world_ref(world).unwrap();
    host.runtime
        .world_mut(world)
        .unwrap()
        .enqueue_canvas_state_update(ipp_core::CanvasStateUpdate {
            extent: Some([100.0, 100.0]),
            units_per_metre: Some(1.0),
        })
        .unwrap();
    let commands = vec![
        Command::Create {
            alias: 1,
            metadata: Default::default(),
            adopt: false,
        },
        Command::Create {
            alias: 2,
            metadata: Default::default(),
            adopt: false,
        },
        Command::PlaceEntity {
            entity: EntityRef::Alias(2),
            placement: EntityPlacementRef {
                parent: Some(EntityRef::Alias(1)),
                before: None,
            },
        },
        Command::insert_value(EntityRef::Alias(2), control_component),
        Command::insert_value(
            EntityRef::Alias(2),
            ComponentValue::GuiLayout(GuiLayout {
                width: 40.0,
                height: 40.0,
                ..Default::default()
            }),
        ),
    ];
    host.runtime
        .world_mut(world)
        .unwrap()
        .enqueue(Batch {
            id: 1,
            operations: commands,
        })
        .unwrap();

    host.runtime
        .frame(0.0)
        .unwrap()
        .worlds
        .remove(&world)
        .unwrap()
        .unwrap()
        .outcomes
        .remove(0)
        .result
        .unwrap();

    let output = ipp_core::OutputRef::canvas(reference);
    host.runtime
        .set_root_output(
            output,
            WorldViewport {
                width: 100,
                height: 100,
                device_pixel_ratio: 1.0,
            },
        )
        .unwrap();
    host.tick_worlds(0.0).unwrap();
    let binding = RootBinding::from(
        host.runtime
            .root_output_binding(reference)
            .unwrap()
            .unwrap(),
    );
    let view = select(
        &mut host.presentation,
        &mut host.runtime,
        &mut host.services,
        binding,
    );
    control_replies(&mut host);
    (host, view, reference)
}

fn physical(host: &mut crate::Host<Platform>, request: u64, input: GuiPhysicalRequest) {
    control(host, request, HostRequestBody::GuiInput(input));
}

fn acquire(host: &mut crate::Host<Platform>, view: PresentationView) -> u64 {
    acquire_with_policy(host, view, false)
}

fn acquire_with_policy(
    host: &mut crate::Host<Platform>,
    view: PresentationView,
    presented_pointer_edges: bool,
) -> u64 {
    physical(
        host,
        100,
        GuiPhysicalRequest::Open {
            view,
            presented_pointer_edges,
            blockers: Vec::new(),
        },
    );
    assert!(host.tick_worlds(0.0).unwrap().is_empty());
    control_replies(host)
        .into_iter()
        .find_map(|reply| match reply.body {
            HostResponseBody::GuiInput(GuiPhysicalResponse::Opened(context)) => Some(context),
            _ => None,
        })
        .unwrap()
}

fn press(host: &mut crate::Host<Platform>, context: u64) {
    physical(
        host,
        101,
        GuiPhysicalRequest::Event {
            context,
            input: GuiPhysicalInput::PointerDown {
                button: ipp_core::services::gui_input::router::GuiPhysicalButton::Primary,
                pointer: 1,
                point: [0.1, 0.1],
            },
        },
    );
}

fn expect_press_on_turn(host: &mut crate::Host<Platform>, expected: usize) {
    for turn in 0..3 {
        assert!(host.tick_worlds(0.0).unwrap().is_empty());
        let replies = control_replies(host);
        let mut matching = replies.iter().filter(|reply| reply.request_id == 101);
        if turn == expected {
            assert!(matches!(
                matching.next().unwrap().body,
                HostResponseBody::GuiInput(GuiPhysicalResponse::Routed {
                    applied: 4,
                    rejected: 0,
                    cancelled: 0,
                    ..
                })
            ));
        }

        assert!(matching.next().is_none());
    }
}

#[test]
fn opt_in_requires_the_latest_canvas_to_have_been_drawn_successfully() {
    for (deferred, partial) in [(false, false), (true, false), (false, true)] {
        let (mut host, view, _) = ordinary();
        let context = acquire_with_policy(&mut host, view, true);
        host.services.busy = deferred;
        host.services.failed_draw_calls = u32::from(partial);
        assert!(host.tick_worlds(0.0).unwrap().is_empty());
        host.services.busy = false;
        host.services.failed_draw_calls = 0;

        press(&mut host, context);
        expect_press_on_turn(&mut host, usize::from(deferred || partial));
    }
}

#[test]
fn a_mixed_pointer_queue_stays_at_the_ordinary_boundary() {
    let (mut host, view, _) = ordinary();
    let context = acquire_with_policy(&mut host, view, true);
    press(&mut host, context);
    physical(
        &mut host,
        102,
        GuiPhysicalRequest::Event {
            context,
            input: GuiPhysicalInput::PointerMove {
                pointer: 1,
                point: [0.12, 0.12],
            },
        },
    );

    expect_press_on_turn(&mut host, 1);
}

#[test]
fn replacing_a_drawn_view_or_its_surface_fences_early_input() {
    let (mut host, view, _) = ordinary();
    acquire_with_policy(&mut host, view, true);

    assert_eq!(
        host.presentation
            .presented_canvas(&host.runtime, &host.services),
        Some(view)
    );
    host.services.surface.context += 1;
    assert!(
        host.presentation
            .presented_canvas(&host.runtime, &host.services)
            .is_none()
    );
    host.services.surface.context -= 1;

    let replacement = select(
        &mut host.presentation,
        &mut host.runtime,
        &mut host.services,
        view.binding,
    );
    assert_ne!(replacement.selection, view.selection);
    assert!(
        host.presentation
            .presented_canvas(&host.runtime, &host.services)
            .is_none()
    );
}

#[test]
fn dedicated_input_handoff_preserves_settlement_order_and_partial_drain() {
    let mut host = crate::Host::<Platform>::new().unwrap();
    host.open_connection(7).unwrap();
    host.receive_connection(7, &ipp_protocol::contract::HELLO)
        .unwrap();
    host.take_connection_response(7).unwrap();
    let (mut host, view, _) = canvas_on(host, ComponentValue::GuiButton(GuiButton::default()));
    let context = acquire(&mut host, view);
    press(&mut host, context);
    let mut replies = Vec::new();

    // The press has only been routed. Its actions still need another frame.
    host.tick_worlds_with_input_output(0.0, |_, responses| {
        replies.extend(responses.map(|bytes| decode_host_response(&bytes, 7).unwrap().request_id));
    })
    .unwrap();
    assert!(!replies.contains(&101));

    for request in [102, 103] {
        physical(
            &mut host,
            request,
            GuiPhysicalRequest::Event {
                context,
                input: GuiPhysicalInput::PointerMove {
                    pointer: 1,
                    point: [0.2, 0.2],
                },
            },
        );
    }

    replies.clear();
    host.tick_worlds_with_input_output(0.0, |id, responses| {
        assert_eq!(id, 7);
        replies.extend(
            responses
                .take(1)
                .map(|bytes| decode_host_response(&bytes, 7).unwrap().request_id),
        );
    })
    .unwrap();
    assert_eq!(replies, [101]);

    // The ordinary drain still owns everything the adapter left behind.
    host.tick_worlds(0.0).unwrap();
    let rest = control_replies(&mut host)
        .into_iter()
        .map(|r| r.request_id)
        .filter(|id| *id >= 101)
        .collect::<Vec<_>>();
    assert_eq!(rest, [102, 103]);
}

#[test]
fn connection_routes_ordinary_canvas_pointer_and_settles_existing_outbox_once() {
    let (mut host, view, _) = ordinary();
    let context = acquire(&mut host, view);
    physical(
        &mut host,
        101,
        GuiPhysicalRequest::Event {
            context,
            input: GuiPhysicalInput::PointerDown {
                button: ipp_core::services::gui_input::router::GuiPhysicalButton::Primary,
                pointer: 1,
                point: [0.1, 0.1],
            },
        },
    );
    physical(
        &mut host,
        102,
        GuiPhysicalRequest::Event {
            context,
            input: GuiPhysicalInput::PointerUp {
                button: ipp_core::services::gui_input::router::GuiPhysicalButton::Primary,
                pointer: 1,
                point: [0.1, 0.1],
            },
        },
    );
    assert!(host.tick_worlds(0.0).unwrap().is_empty());
    assert!(
        control_replies(&mut host)
            .iter()
            .all(|reply| !matches!(reply.request_id, 101 | 102))
    );
    // A multiplexed connection keeps all replies at the ordinary boundary.
    assert!(
        host.tick_worlds_with_input_output(0.0, |_, _| panic!("multiplexed handoff"))
            .unwrap()
            .is_empty()
    );
    let replies = control_replies(&mut host);
    let outcomes: Vec<_> = replies
        .into_iter()
        .filter_map(|reply| match reply.body {
            HostResponseBody::GuiInput(response) => Some((reply.request_id, response)),
            _ => None,
        })
        .collect();
    assert!(
        matches!(
            &outcomes[..],
            [
                (
                    101,
                    GuiPhysicalResponse::Routed {
                        applied: 4,
                        rejected: 0,
                        cancelled: 0,
                        error: None,
                        ..
                    }
                ),
                (
                    102,
                    GuiPhysicalResponse::Routed {
                        applied: 3,
                        rejected: 0,
                        cancelled: 0,
                        error: None,
                        ..
                    }
                )
            ]
        ),
        "{outcomes:?}"
    );
    host.tick_worlds(0.0).unwrap();
    assert!(control_replies(&mut host).is_empty());
}

#[test]
fn replacement_releases_queued_payloads_before_binding_the_new_context() {
    let (mut host, view, _) = ordinary();
    let context = acquire(&mut host, view);
    physical(
        &mut host,
        101,
        GuiPhysicalRequest::Event {
            context,
            input: GuiPhysicalInput::PointerDown {
                button: ipp_core::services::gui_input::router::GuiPhysicalButton::Primary,
                pointer: 1,
                point: [0.1, 0.1],
            },
        },
    );
    assert!(host.tick_worlds(0.0).unwrap().is_empty());
    physical(
        &mut host,
        102,
        GuiPhysicalRequest::Open {
            view,
            presented_pointer_edges: false,
            blockers: Vec::new(),
        },
    );
    assert!(host.process_host_requests().is_empty());
    let replies = control_replies(&mut host);
    assert!(replies.iter().any(|reply| matches!(
        reply.body,
        HostResponseBody::GuiInput(GuiPhysicalResponse::Routed {
            applied: 0,
            cancelled: 4,
            ..
        })
    )));
    assert!(replies.iter().any(|reply| matches!(reply.body, HostResponseBody::GuiInput(GuiPhysicalResponse::Revoked(old)) if old == context)));
    assert!(replies.iter().any(|reply| matches!(reply.body, HostResponseBody::GuiInput(GuiPhysicalResponse::Opened(new)) if new != context)));
    assert!(host.tick_worlds(0.0).unwrap().is_empty());
    assert!(control_replies(&mut host).is_empty());
}

#[test]
fn wheel_terminal_reports_fresh_hit_without_prior_pointer_motion() {
    let (mut host, view, reference) = ordinary();
    let context = acquire(&mut host, view);
    for (request, point, expected) in [(101, [0.1, 0.1], true), (102, [0.9, 0.9], false)] {
        physical(
            &mut host,
            request,
            GuiPhysicalRequest::Event {
                context,
                input: GuiPhysicalInput::Wheel {
                    point,
                    delta: [0.0, 1.0],
                    shift: false,
                },
            },
        );
        host.tick_worlds(0.0).unwrap();
        let reply = control_replies(&mut host)
            .into_iter()
            .find(|reply| reply.request_id == request)
            .unwrap();
        let HostResponseBody::GuiInput(GuiPhysicalResponse::Routed {
            hit,
            applied,
            rejected,
            cancelled,
            ..
        }) = reply.body
        else {
            panic!("wheel terminal");
        };
        assert_eq!((applied, rejected, cancelled), (0, 0, 0));
        assert_eq!(hit.is_some(), expected);
        if let Some(hit) = hit {
            assert_eq!(hit.target.world, reference.into());
            assert_eq!(hit.target.component, ComponentValue::GUI_BUTTON);
            assert!(hit.target.incarnation > 0);
            assert!(hit.path.is_empty());
        }
    }
}

#[test]
fn protected_capture_refuses_sensitive_fields_on_a_child_surface() {
    use ipp_core::WorldAttachment;
    use ipp_core::components::{FlatSurface, GuiTextInput};
    use ipp_core::systems::{surface::SurfaceSystem, world_attachment::WorldAttachmentSystem};

    let (mut host, _, child) = canvas_with(ComponentValue::GuiTextInput(GuiTextInput {
        sensitive: true,
        ..Default::default()
    }));
    let runtime = &mut host.runtime;
    let (output, viewport, publication) = runtime.root_output(child.id()).unwrap();
    let mut pixels = vec![255; 100 * 100 * 4];
    crate::services::protected_capture::protect(
        runtime,
        output,
        publication,
        viewport,
        &mut pixels,
    )
    .unwrap();
    assert!(pixels.as_chunks::<4>().0.contains(&[0, 0, 0, 255]));
    assert!(pixels.as_chunks::<4>().0.contains(&[255; 4]));

    // The local rectangle cannot protect the same field on a projected surface.
    runtime.clear_root_output(child.id());
    let mut systems = crate::test_support::TEST_CAMERA_SYSTEMS.to_vec();
    systems.extend([SurfaceSystem::ID, WorldAttachmentSystem::ID]);
    let parent = runtime.create_world(Default::default(), &systems).unwrap();
    let entities = apply(
        runtime,
        parent,
        Batch {
            id: 1,
            operations: vec![
                Command::Create {
                    alias: 1,
                    metadata: Default::default(),
                    adopt: false,
                },
                Command::insert_value(
                    EntityRef::Alias(1),
                    ComponentValue::Camera(Default::default()),
                ),
                Command::Create {
                    alias: 2,
                    metadata: Default::default(),
                    adopt: false,
                },
                Command::insert_value(
                    EntityRef::Alias(2),
                    ComponentValue::FlatSurface(FlatSurface {
                        width: 1.0,
                        height: 1.0,
                        ..Default::default()
                    }),
                ),
                Command::insert_value(
                    EntityRef::Alias(2),
                    ComponentValue::WorldAttachment(WorldAttachment::surface(output)),
                ),
            ],
        },
    );
    let camera = runtime
        .bind_output(
            runtime.world_ref(parent).unwrap(),
            entities[0].1,
            OutputKind::Camera,
        )
        .unwrap();
    runtime.set_root_output(camera, viewport).unwrap();
    runtime.frame(0.0).unwrap();
    let (_, _, publication) = runtime.root_output(parent).unwrap();
    assert!(
        crate::services::protected_capture::protect(
            runtime,
            camera,
            publication,
            viewport,
            &mut pixels
        )
        .is_none()
    );
}
