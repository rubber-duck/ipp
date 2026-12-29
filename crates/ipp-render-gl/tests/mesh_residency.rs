//! Focused failure injection for real resource/renderer policies; GL harnesses own image evidence.

mod support;
#[path = "support/world_presentation.rs"]
mod world_presentation;

use ipp_core::{Batch, Command, EntityRef};
use ipp_core::{
    ComponentValue, EntityId, MeshAsset, MeshKey, MeshUpload, WorldContext,
    components::{MeshInstance, Transform, UnlitMaterial},
    services::asset_management::{Asset, AssetLoadStatus, AssetTypeId, AssetUploadIdentity},
};
use ipp_render_gl::RenderError;
use ipp_render_gl::{RenderDevice, RenderService};
use std::{any::Any, rc::Rc};
use support::*;
use world_presentation::present_world;

fn triangle() -> Vec<u8> {
    let mut bytes = b"IPPM".to_vec();
    for value in [1u32, 3, 3] {
        bytes.extend(value.to_le_bytes());
    }
    for position in [[-1.0f32, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]] {
        for value in position.into_iter().chain([1.0, 1.0, 1.0]) {
            bytes.extend(value.to_le_bytes());
        }
    }
    for index in [0u16, 1, 2] {
        bytes.extend(index.to_le_bytes());
    }
    bytes
}

fn renderable(world: &mut WorldContext<'_>, asset: u64, x: f32) -> EntityId {
    let values = vec![
        ComponentValue::MeshInstance(MeshInstance {
            source: format!("asset://1/{asset}").into(),
            variant: 0,
        }),
        ComponentValue::Transform(Transform {
            x,
            ..Transform::default()
        }),
        ComponentValue::UnlitMaterial(UnlitMaterial::default()),
    ];
    let values = {
        let mut values = values;
        values.push(ComponentValue::PickingGeometry(
            ipp_core::components::PickingGeometry::default(),
        ));
        values
    };
    create(world, values)
}

fn upload(world: &mut WorldContext<'_>, asset: u64) {
    world
        .enqueue_mesh(MeshUpload {
            id: asset + 100,
            key: MeshKey {
                asset,
                variant: 0,
            },
            bytes: triangle(),
        })
        .unwrap();
    update(world).unwrap();
}

fn assert_cpu_usable(world: &mut WorldContext<'_>, asset: u64, _entity: EntityId) {
    let key = MeshKey {
        asset,
        variant: 0,
    };
    assert!(
        world.mesh(key).is_none(),
        "GPU meshes release bulk CPU streams"
    );
    assert_eq!(world.mesh_metadata(key).unwrap().vertex_count(), 3);
    {
        world
            .enqueue_geometry_pick(
                99,
                ipp_core::GeometryPickQuery {
                    x: 0.5,
                    y: 0.5,
                    width: 100,
                    height: 100,
                    include_view_plane: false,
                },
            )
            .unwrap();
        let report = update(world).unwrap();
        let hit = report.geometry_picks[0].result.unwrap().unwrap();
        assert_eq!((hit.entity, hit.part, hit.distance), (_entity, 0, 5.0));
    }
}

#[test]
fn frame_accounting_reports_between_frame_uploads_once() {
    let mut host = support::task_scheduler::host();
    let (mut world, mut renderer, _) = setup(&mut host);
    upload(&mut world, 1);

    // Uploads completed between renders belong to the next completed render.
    let first = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(first.uploaded_bytes, 78);
    let second =
        present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(second.uploaded_bytes, 0);
    assert_eq!(
        renderer.viewport_limits(),
        Some(ipp_render_gl::ViewportLimits {
            max_width: 4096,
            max_height: 4096,
        })
    );
}

#[test]
fn failed_shared_upload_is_cached_preserves_cpu_and_does_not_block_ready_draws() {
    let mut host = support::task_scheduler::host();
    let (mut world, mut renderer, state) = setup(&mut host);
    state.failed_attempts_remaining.set(1);
    upload(&mut world, 1);
    upload(&mut world, 2);
    let first = renderable(&mut world, 1, 0.0);
    // Keep both failure-injection cases inside the camera frustum so this
    // checks resource readiness independently of spatial culling.
    renderable(&mut world, 1, -2.0);
    renderable(&mut world, 2, 2.0);
    assert_eq!(
        state.mesh_attempts.get(),
        2,
        "loading attempts each shared mesh before any draw"
    );

    let stats = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((stats.draw_calls, stats.failed_draw_calls), (1, 2));
    assert_eq!((state.mesh_attempts.get(), state.live_meshes.get()), (2, 1));
    assert_eq!(
        non_program_residency(&world),
        2 * metadata_bytes() + 78,
        "compact CPU metadata and one successful GPU allocation"
    );
    let failed = world
        .resolve_asset_key(AssetUploadIdentity {
            kind: ipp_core::MESH_TYPE,
            asset: 1,
            variant: 0,
        })
        .unwrap();
    assert!(matches!(
        world.asset_resources().get(failed).unwrap().status(),
        AssetLoadStatus::Failed(_)
    ));
    assert_cpu_usable(&mut world, 1, first);
    for _ in 0..3 {
        let stats = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
        assert_eq!(
            (
                stats.draw_calls,
                stats.failed_draw_calls,
                stats.uploaded_bytes
            ),
            (1, 2, 0)
        );
    }
    assert_eq!(
        state.mesh_attempts.get(),
        2,
        "same failed shared resource must not retry per instance/frame"
    );
    assert_eq!(
        state.ended_frames.get(),
        4,
        "program preparation is separate from the four completed draws"
    );

    let world_id = world.id();
    drop(world);
    renderer.unload_host(&mut host).unwrap();
    host.flush_resource_lifecycle();
    let mut world = host.world_mut(world_id).unwrap();
    assert_eq!(state.live_meshes.get(), 0);
    let stats = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((stats.draw_calls, stats.failed_draw_calls), (3, 0));
    assert_eq!((state.mesh_attempts.get(), state.live_meshes.get()), (4, 2));
    drop(world);
    renderer.unload_host(&mut host).unwrap();
    host.flush_resource_lifecycle();
    assert_eq!(state.live_meshes.get(), 0);
}

struct Blob(Vec<u8>);

impl Asset for Blob {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn decoded(&self) -> &dyn Any {
        self
    }

    fn resident_bytes(&self) -> usize {
        self.0.len()
    }
}

#[test]
fn cpu_residency_above_former_quota_does_not_suppress_mesh_upload() {
    let mut host = support::task_scheduler::host();
    let (mut world, mut renderer, state) = setup(&mut host);
    let bytes = 17 << 20;
    let blob = AssetUploadIdentity {
        kind: AssetTypeId(42),
        asset: 7,
        variant: 0,
    };
    world
        .asset_resources_mut()
        .register_loader(blob.kind, move || {
            support::task_scheduler::blob_loader(move |_| Ok(Blob(vec![0; bytes])))
        })
        .unwrap();
    let blob = world.asset_resources_mut().upload(blob, vec![0]).unwrap();
    upload(&mut world, 1);
    let entity = renderable(&mut world, 1, 0.0);

    let stats = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (
            stats.draw_calls,
            stats.failed_draw_calls,
            stats.uploaded_bytes
        ),
        (1, 0, 78)
    );
    assert_eq!(state.mesh_attempts.get(), 1);
    assert_eq!(non_program_residency(&world), bytes + metadata_bytes() + 78);
    assert_cpu_usable(&mut world, 1, entity);

    world.asset_resources_mut().release(blob);
    let world_id = world.id();
    drop(world);
    host.flush_resource_lifecycle();
    let mut world = host.world_mut(world_id).unwrap();
    let stats = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (stats.draw_calls, stats.failed_draw_calls),
        (1, 0),
        "releasing other CPU data preserves the loaded mesh"
    );
    assert_eq!(state.mesh_attempts.get(), 1);
    let world_id = world.id();
    drop(world);
    renderer.unload_host(&mut host).unwrap();
    host.flush_resource_lifecycle();
    let mut world = host.world_mut(world_id).unwrap();
    let stats = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((stats.draw_calls, stats.failed_draw_calls), (1, 0));
    assert_eq!(state.mesh_attempts.get(), 2);
    assert_eq!(non_program_residency(&world), metadata_bytes() + 78);
}

#[test]
fn detached_demanded_mesh_publishes_cpu_metadata_and_requeues_gpu_recovery() {
    use ipp_core::services::asset_management::{AssetSource, formats::mesh_metadata::MeshMetadata};

    let mut host = support::task_scheduler::host();
    host.register_stream_resource_provider("https").unwrap();
    let (mut world, mut renderer, state) = setup(&mut host);
    renderer.set_asset_context_active(false);
    let source = "https://fixture/detached-picking.ippm";
    create(
        &mut world,
        vec![
            ComponentValue::MeshInstance(MeshInstance {
                source: source.into(),
                variant: 0,
            }),
            ComponentValue::PickingGeometry(ipp_core::components::PickingGeometry::default()),
            ComponentValue::Transform(Transform::default()),
        ],
    );
    drop(world);
    support::progress_evaluation_assets(&mut host);
    let request = host
        .take_resource_requests()
        .into_iter()
        .find(|request| *request.source == *source)
        .expect("demanded mesh request");
    host.complete_resource(request.id, Ok(triangle())).unwrap();

    support::progress_evaluation_assets(&mut host);

    let key = host
        .asset_resources()
        .find(&AssetSource {
            kind: ipp_core::MESH_TYPE,
            uri: source.into(),
            variant: 0,
        })
        .unwrap();
    let resource = host.asset_resources().get(key).unwrap();
    assert_eq!(resource.status(), &AssetLoadStatus::Loaded);
    assert!(resource.representation().decoded);
    assert_eq!(resource.representation().graphics_ready, Some(false));
    assert!(
        host.asset_resources()
            .get_typed::<MeshMetadata>(key)
            .is_some()
    );
    assert_eq!(state.mesh_attempts.get(), 0);

    renderer.unload_host(&mut host).unwrap();
    host.flush_resource_lifecycle();
    assert!(
        host.asset_resources()
            .get_typed::<MeshMetadata>(key)
            .is_some(),
        "context invalidation retains evaluation metadata"
    );
    renderer.set_asset_context_active(true);
    support::progress_assets(&mut host);
    let recovery = host.take_resource_requests().pop().unwrap();
    assert!(recovery.recovery);
    host.complete_resource(recovery.id, Ok(triangle())).unwrap();
    support::progress_assets(&mut host);

    assert_eq!(state.mesh_attempts.get(), 1);
    let resource = host.asset_resources().get(key).unwrap();
    assert_eq!(resource.status(), &AssetLoadStatus::Loaded);
    assert_eq!(resource.representation().graphics_ready, Some(true));
}

#[test]
fn detached_progress_defers_pending_font_and_drawing_gpu_preparation() {
    use ipp_core::services::asset_management::{
        AssetLoadStatus, formats::drawing::DRAWING_TYPE, formats::font::FONT_TYPE,
    };

    let mut host = support::task_scheduler::host();
    let state = Rc::new(DeviceState::default());
    let renderer = RenderService::new(TestDevice(state.clone())).unwrap();
    renderer.install(&mut host).unwrap();
    let font = host
        .asset_resources_mut()
        .upload(
            AssetUploadIdentity {
                kind: FONT_TYPE,
                asset: 1,
                variant: 0,
            },
            surface_font(),
        )
        .unwrap();
    let drawing = host
        .asset_resources_mut()
        .upload(
            AssetUploadIdentity {
                kind: DRAWING_TYPE,
                asset: 2,
                variant: 0,
            },
            surface_drawing(),
        )
        .unwrap();
    state.context_lost.set(true);

    support::progress_assets(&mut host);
    assert_eq!(state.surface_path_attempts.get(), 1);
    for _ in 0..4 {
        support::progress_evaluation_assets(&mut host);
    }
    assert_eq!(
        state.surface_path_attempts.get(),
        1,
        "detached progress must not retry graphics-owned Surface preparation"
    );
    assert_ne!(
        host.asset_resources().get(font).unwrap().status(),
        &AssetLoadStatus::Loaded
    );
    assert_ne!(
        host.asset_resources().get(drawing).unwrap().status(),
        &AssetLoadStatus::Loaded
    );

    state.context_lost.set(false);
    renderer.set_asset_context_active(true);
    support::progress_assets(&mut host);
    assert_eq!(state.surface_path_attempts.get(), 3);
    assert_eq!(
        host.asset_resources().get(font).unwrap().status(),
        &AssetLoadStatus::Loaded
    );
    assert_eq!(
        host.asset_resources().get(drawing).unwrap().status(),
        &AssetLoadStatus::Loaded
    );
}

#[test]
fn surface_draw_failure_restores_mesh_culling_state() {
    use ipp_core::components::CanvasDrawing;
    use support::canvas::CanvasSurface;

    let mut host = support::task_scheduler::host();
    host.io_mut().register_stream("fixture://").unwrap();
    let (mut world, mut renderer, state) = setup(&mut host);
    renderable(&mut world, 41, 0.0);
    upload(&mut world, 41);
    let world_id = world.id();
    drop(world);
    let surface = CanvasSurface::new(
        &mut host,
        world_id,
        0.0,
        vec![ComponentValue::CanvasDrawing(CanvasDrawing {
            source: "fixture:///drawing.ippd".into(),
            ..Default::default()
        })],
    );
    for _ in 0..16 {
        support::progress_assets(&mut host);
        for request in host.take_resource_requests() {
            host.complete_resource(request.id, Ok(surface_drawing()))
                .unwrap();
        }
        host.frame(0.0).unwrap();
        if surface.publication(&host).entries.len() == 1 {
            break;
        }
    }
    assert_eq!(surface.publication(&host).entries.len(), 1);
    let mut world = host.world_mut(world_id).unwrap();

    state.fail_surface_state_start.set(true);
    let error = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap_err();
    assert!(error.contains("injected Surface state failure"), "{error}");
    assert!(!state.surface_double_sided.get());
    assert_eq!(&*state.surface_state_changes.borrow(), &[true, false]);
    assert_eq!(state.ended_frames.get(), 1);

    state.fail_surface_state_start.set(false);
    state.surface_state_changes.borrow_mut().clear();
    state.fail_surface_draw.set(true);
    let error = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap_err();
    assert!(error.contains("injected Surface draw failure"), "{error}");
    assert!(!state.surface_double_sided.get());
    assert_eq!(&*state.surface_state_changes.borrow(), &[true, false]);
    assert_eq!(state.ended_frames.get(), 2);

    state.fail_surface_draw.set(false);
    let stats = present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(stats.draw_calls, 2);
    assert_eq!(
        &*state.surface_state_changes.borrow(),
        &[true, false, true, false]
    );
    assert_eq!(state.ended_frames.get(), 3);
    assert!(!state.surface_double_sided.get());
}

#[test]
fn shadow_pass_restores_target_after_error_reuses_storage_and_releases_on_unload() {
    use ipp_core::components::{Light, PbrMaterial};
    let mut host = support::task_scheduler::host();
    let (mut world, mut renderer, state) = setup(&mut host);
    create(
        &mut world,
        vec![
            ComponentValue::Transform(Transform::default()),
            ComponentValue::MeshInstance(MeshInstance {
                source: "asset://1/22".into(),
                variant: 0,
            }),
            ComponentValue::PbrMaterial(PbrMaterial::default()),
        ],
    );
    let spot = create(
        &mut world,
        vec![
            ComponentValue::Transform(Transform {
                z: 4.0,
                ..Transform::default()
            }),
            ComponentValue::Light(Light {
                kind: 2,
                cast_shadows: true,
                ..Light::default()
            }),
        ],
    );
    upload(&mut world, 22);
    let world_id = world.id();
    drop(world);
    host.flush_resource_lifecycle();
    let mut world = host.world_mut(world_id).unwrap();
    state.fail_shadow_draw.set(true);
    assert!(present_world!(render_frame, &mut renderer, host, world, 100, 100).is_err());
    assert!(
        !state.shadow_pass.get(),
        "Failed depth draw must leave the shadow target"
    );
    assert_eq!(state.live_shadow_maps.get(), 1);
    assert_eq!(state.ended_frames.get(), 1);
    state.fail_shadow_draw.set(false);
    let stats = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(stats.shadow_draw_calls, 1);
    assert_eq!(stats.shadow_resident_bytes, 4 * 1024 * 1024);
    assert_eq!(state.live_shadow_maps.get(), 1);
    let world_id = world.id();
    drop(world);
    renderer.unload_host(&mut host).unwrap();
    host.flush_resource_lifecycle();
    let mut world = host.world_mut(world_id).unwrap();
    assert_eq!(state.live_shadow_maps.get(), 0);
    // Removing the sole caster light also releases a subsequently recreated map.
    upload(&mut world, 22);
    let world_id = world.id();
    drop(world);
    host.flush_resource_lifecycle();
    let mut world = host.world_mut(world_id).unwrap();
    present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    world
        .enqueue(Batch {
            id: 99,
            operations: vec![Command::Delete {
                entity: EntityRef::Handle(spot),
            }],
        })
        .unwrap();
    update(&mut world).unwrap();
    present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(state.live_shadow_maps.get(), 0);
}

#[test]
fn excess_lights_keep_drawing_with_per_draw_shader_capacity() {
    use ipp_core::components::{Light, PbrMaterial};
    let mut host = support::task_scheduler::host();
    let (mut world, mut renderer, _) = setup(&mut host);
    create(
        &mut world,
        vec![
            ComponentValue::Transform(Transform::default()),
            ComponentValue::MeshInstance(MeshInstance {
                source: "asset://1/23".into(),
                variant: 0,
            }),
            ComponentValue::PbrMaterial(PbrMaterial::default()),
        ],
    );
    upload(&mut world, 23);
    for _ in 0..8 {
        create(
            &mut world,
            vec![
                ComponentValue::Transform(Transform::default()),
                ComponentValue::Light(Light::default()),
            ],
        );
    }
    assert_eq!(
        present_world!(render_frame, &mut renderer, host, world, 100, 100)
            .unwrap()
            .draw_calls,
        1
    );
    create(
        &mut world,
        vec![
            ComponentValue::Transform(Transform::default()),
            ComponentValue::Light(Light::default()),
        ],
    );
    assert_eq!(
        present_world!(finish; render_frame, &mut renderer, host, world, 100, 100)
            .unwrap()
            .draw_calls,
        1
    );
}

#[test]
fn device_replacement_releases_old_payloads() {
    let mut host = support::task_scheduler::host();
    let (mut world, mut renderer, old) = setup(&mut host);
    upload(&mut world, 1);
    renderable(&mut world, 1, 0.0);
    assert_eq!(
        present_world!(render_frame, &mut renderer, host, world, 100, 100)
            .unwrap()
            .draw_calls,
        1
    );
    assert_eq!(old.live_meshes.get(), 1);
    let world_id = world.id();
    drop(world);

    let next = Rc::new(DeviceState::default());
    renderer
        .replace_device(&mut host, TestDevice(next.clone()))
        .unwrap();
    assert_eq!(
        old.live_meshes.get(),
        0,
        "old GPU handles must be destroyed by the old device"
    );
    assert_eq!(
        next.live_meshes.get(),
        0,
        "the new device cannot receive old-handle destruction"
    );
    let world = host.world_mut(world_id).unwrap();
    let stats = present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((stats.draw_calls, stats.failed_draw_calls), (1, 0));
    assert_eq!(old.mesh_attempts.get(), 1);
    assert_eq!((next.mesh_attempts.get(), next.live_meshes.get()), (1, 1));
}

fn metadata_bytes() -> usize {
    let mesh = MeshAsset::decode(&triangle()).unwrap();
    ipp_core::services::asset_management::formats::mesh_metadata::MeshMetadata::from_owned_mesh(
        mesh,
    )
    .resident_bytes()
}

/// Resource readiness must reach every World through the Host lifecycle boundary.
fn render_host_frame<D: RenderDevice>(
    renderer: &mut RenderService<D>,
    host: &mut ipp_core::HostRuntime,
    world_id: ipp_core::WorldId,
) -> FrameStats {
    render_frame(renderer, host, world_id, 100, 100).unwrap()
}

fn non_program_residency(world: &WorldContext<'_>) -> usize {
    world
        .asset_resources()
        .iter()
        .filter(|resource| resource.source().kind != AssetTypeId(14))
        .map(|resource| resource.stats().resident_bytes)
        .sum()
}

#[test]
fn graphics_loss_and_failed_recovery_keep_cpu_picking_and_metadata_available() {
    let mut host = support::task_scheduler::host();
    let (mut world, mut renderer, state) = setup(&mut host);
    let entity = renderable(&mut world, 71, 0.0);
    upload(&mut world, 71);
    let world_id = world.id();
    drop(world);
    assert_eq!(
        render_host_frame(&mut renderer, &mut host, world_id).draw_calls,
        1
    );
    renderer.unload_host(&mut host).unwrap();
    host.flush_resource_lifecycle();
    let provider = host
        .asset_resources()
        .iter()
        .find(|provider| provider.source().kind == ipp_core::MESH_TYPE)
        .unwrap();
    let key = provider.key();
    assert!(provider.decoded_available());
    assert_eq!(provider.graphics_ready(), Some(false));
    assert_eq!(provider.graphics_bytes(), Some(0));
    assert_eq!(provider.stats().resident_bytes, metadata_bytes());
    state.failed_attempts_remaining.set(1);
    let mut world = host.world_mut(world_id).unwrap();
    assert_cpu_usable(&mut world, 71, entity);
    drop(world);
    let stats = render_host_frame(&mut renderer, &mut host, world_id);
    assert_eq!((stats.draw_calls, stats.failed_draw_calls), (0, 1));
    let mut world = host.world_mut(world_id).unwrap();
    assert_cpu_usable(&mut world, 71, entity);
    let provider = world.asset_resources().get(key).unwrap();
    assert!(matches!(provider.status(), AssetLoadStatus::Failed(_)));
    assert!(provider.decoded_available());
    assert_eq!(provider.stats().resident_bytes, metadata_bytes());
    drop(world);
    renderer.unload_host(&mut host).unwrap();
    host.flush_resource_lifecycle();
    assert_eq!(
        render_host_frame(&mut renderer, &mut host, world_id).draw_calls,
        1
    );
    let world = host.world_mut(world_id).unwrap();
    assert_eq!(
        world.asset_resources().get(key).unwrap().graphics_ready(),
        Some(true)
    );
}

#[test]
fn atlas_allocation_failure_keeps_lighting_and_does_not_retry_every_frame() {
    use ipp_core::components::{Light, PbrMaterial};
    let mut host = support::task_scheduler::host();
    let (mut world, mut renderer, state) = setup(&mut host);
    create(
        &mut world,
        vec![
            ComponentValue::Transform(Transform::default()),
            ComponentValue::MeshInstance(MeshInstance {
                source: "asset://1/72".into(),
                variant: 0,
            }),
            ComponentValue::PbrMaterial(PbrMaterial::default()),
        ],
    );
    create(
        &mut world,
        vec![
            ComponentValue::Transform(Transform {
                z: 4.0,
                ..Default::default()
            }),
            ComponentValue::Light(Light {
                kind: 2,
                cast_shadows: true,
                ..Default::default()
            }),
        ],
    );
    upload(&mut world, 72);
    let world_id = world.id();
    drop(world);
    host.flush_resource_lifecycle();
    let mut world = host.world_mut(world_id).unwrap();
    state.fail_shadow_allocation.set(true);
    for _ in 0..3 {
        let stats = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
        assert_eq!(
            stats.draw_calls,
            1,
            "{stats:?} {:?}",
            world
                .asset_resources()
                .iter()
                .map(|r| (r.source(), r.status()))
                .collect::<Vec<_>>()
        );
        assert_eq!(stats.shadow_draw_calls, 0);
        assert_eq!(stats.unshadowed_lights, 1);
    }
    assert_eq!(state.shadow_attempts.get(), 1);
    assert_eq!(state.live_shadow_maps.get(), 0);
}

#[test]
fn culled_text_surface_reuses_retained_glyphs_when_visible_again() {
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, entity) = text_surface_scene(&mut host);
    let mut world = host.world_mut(world_id).unwrap();
    let first = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (first.glyph_misses, first.glyph_populates, first.glyph_pages),
        (1, 0, 0)
    );
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    let cold = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((cold.glyph_populates, cold.gui_batches), (1, 1), "{cold:?}");
    let uploads = state.gui_batch_writes.get();
    let populations = state.atlas_populations.get();

    // Behind the perspective camera at different quality distances: no work or retirement.
    for z in [10.0, 100.0, 1000.0] {
        place(&mut world, entity.anchor, z);
        let culled = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
        drop(world);
        let publication = host
            .publication(host.latest_publication(world_id).unwrap())
            .unwrap();
        let edge = publication
            .attachments
            .iter()
            .find(|edge| edge.anchor == entity.anchor)
            .unwrap();
        assert_eq!(edge.placement[14], f64::from(z));
        world = host.world_mut(world_id).unwrap();
        assert_eq!(
            (culled.draw_calls, culled.gui_batches),
            (0, 0),
            "{culled:?}"
        );
        assert_eq!(
            (
                culled.uploaded_bytes,
                culled.gui_rebuilds,
                culled.glyph_page_retirements
            ),
            (0, 0, 0)
        );
        assert_eq!(culled.glyph_pages, 1);
        assert!(culled.gui_resident_bytes > 0);
    }

    place(&mut world, entity.anchor, 0.0);
    let visible =
        present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(visible.gui_batches, 1, "{visible:?}");
    assert_eq!(visible.uploaded_bytes, 0);
    assert_eq!(visible.gui_rebuilds, 0);
    assert_eq!(visible.gui_allocations, 0);
    assert_eq!(visible.glyph_misses, 0);
    assert_eq!(visible.glyph_populates, 0);
    assert_eq!(state.gui_batch_writes.get(), uploads);
    assert_eq!(state.atlas_populations.get(), populations);
}

#[test]
fn recoverable_glyph_population_failure_keeps_analytic_text_and_backs_off() {
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, _) = text_surface_scene(&mut host);
    let mut world = host.world_mut(world_id).unwrap();
    let first = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (first.glyph_misses, first.glyph_populates, first.glyph_pages),
        (1, 0, 0)
    );
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    state
        .fail_atlas_begin
        .replace(Some(RenderError::RenderDevice(
            "injected atlas failure".into(),
        )));
    let failed = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(failed.glyph_population_failures, 1, "{failed:?}");
    assert_eq!((failed.glyph_populates, failed.gui_batches), (0, 0));
    assert_eq!((failed.draw_calls, failed.failed_draw_calls), (1, 0));
    assert_eq!(state.analytic_glyph_draws.get(), 2);
    assert!(!state.atlas_target_bound.get());

    // The glyph waits before retrying, so a persistent failure is not paid every frame.
    state.fail_atlas_begin.replace(None);
    let waiting = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(waiting.glyph_population_failures, 0);
    assert_eq!(waiting.draw_calls, 1);
    assert_eq!(state.atlas_populations.get(), 1);
    assert_eq!(state.analytic_glyph_draws.get(), 3);

    drop(world);
    let populated = (0..8)
        .map(|_| render_frame(&mut renderer, &mut host, world_id, 100, 100).unwrap())
        .find(|stats| stats.glyph_populates == 1)
        .expect("backed-off glyph is populated again");
    assert_eq!(populated.gui_batches, 1);
    assert_eq!(state.atlas_populations.get(), 2);
}

#[test]
fn glyph_population_context_loss_and_restore_failures_fail_the_frame() {
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, _) = text_surface_scene(&mut host);
    let mut world = host.world_mut(world_id).unwrap();
    let first = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (first.glyph_misses, first.glyph_populates, first.glyph_pages),
        (1, 0, 0)
    );
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    state
        .fail_atlas_begin
        .replace(Some(RenderError::ContextLost));
    let error = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap_err();
    assert_eq!(error, RenderError::ContextLost.to_string());
    assert!(!state.atlas_target_bound.get());

    // A failure to restore the host target must fail the frame, not hide as a miss.
    state.fail_atlas_begin.replace(None);
    state.fail_atlas_end.replace(Some(RenderError::RenderDevice(
        "injected atlas restore failure".into(),
    )));
    let attempts = state.atlas_populations.get();
    drop(world);
    let error = (0..8)
        .find_map(|_| render_frame(&mut renderer, &mut host, world_id, 100, 100).err())
        .expect("retried population reports the restore failure");
    assert!(error.contains("injected atlas restore failure"), "{error}");
    assert_eq!(state.atlas_populations.get(), attempts + 1);
}

#[test]
fn reused_glyph_population_binds_each_atlas_page_once_and_restores_once() {
    let mut host = support::task_scheduler::host();
    // Each glyph fills more than half a page, so three glyphs need three pages.
    let (mut renderer, state, world_id, _) =
        text_run_scene(&mut host, glyph_font(3, 10, 130.0), &[0, 1, 2]);
    let mut world = host.world_mut(world_id).unwrap();
    let first = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (first.glyph_misses, first.glyph_populates, first.glyph_pages),
        (3, 0, 0)
    );
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    let cold = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (cold.glyph_misses, cold.glyph_populates),
        (3, 3),
        "{cold:?}"
    );
    assert_eq!(cold.glyph_pages, 3);
    assert_eq!(
        state.atlas_populations.get(),
        3,
        "one target switch per page"
    );
    assert_eq!(
        state.atlas_restores.get(),
        1,
        "the host target is restored once"
    );
    assert_eq!(cold.gui_batches, 3, "one glyph batch per page");
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    let warm = present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((warm.glyph_misses, warm.glyph_populates), (0, 0));
    assert_eq!((warm.uploaded_bytes, warm.gui_rebuilds), (0, 0));
    assert_eq!(warm.gui_batches, 3);
    assert_eq!(state.atlas_populations.get(), 3);
    assert_eq!(state.atlas_restores.get(), 1);
}

#[test]
fn population_budget_defers_misses_and_resumes_next_frame() {
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, _) =
        text_run_scene(&mut host, glyph_font(3, 1000, 1.0), &[0, 1, 2]);
    renderer.set_glyph_population_budget_ms(0.0);
    let mut world = host.world_mut(world_id).unwrap();

    let paused = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((paused.glyph_misses, paused.glyph_populates), (3, 0));
    assert_eq!(paused.gui_batches, 0);
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    renderer.set_glyph_population_budget_ms(f64::MIN_POSITIVE);
    for missing in [3, 2, 1] {
        let frame = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
        assert_eq!((frame.glyph_misses, frame.glyph_populates), (missing, 1));
        assert_eq!(frame.gui_batches, u32::from(missing == 1));
    }
    assert_eq!(state.analytic_glyph_draws.get(), 3);

    let warm = present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((warm.glyph_misses, warm.glyph_populates), (0, 0));
    assert_eq!(warm.uploaded_bytes, 0);
}

#[test]
fn only_reused_text_reaches_the_atlas_within_the_time_budget() {
    let count = 48;
    let ids: Vec<u32> = (0..count).collect();
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, _) =
        text_run_scene(&mut host, glyph_font(count, 1000, 1.0), &ids);
    let mut world = host.world_mut(world_id).unwrap();
    let first = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (first.glyph_misses, first.glyph_populates, first.glyph_pages),
        (count, 0, 0)
    );
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    // The default budget covers them at the estimated cost: one population pass,
    // and the run samples the atlas in its second frame.
    let cold = present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((cold.glyph_misses, cold.glyph_populates), (count, count));
    assert_eq!(cold.gui_batches, 1, "{cold:?}");
    assert_eq!(state.analytic_glyph_draws.get(), 1);
    assert_eq!(state.atlas_restores.get(), 1);
}

#[test]
fn context_loss_during_glyph_population_reaches_recovery_and_repopulates() {
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, _) = text_surface_scene(&mut host);
    let mut world = host.world_mut(world_id).unwrap();
    let first = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (first.glyph_misses, first.glyph_populates, first.glyph_pages),
        (1, 0, 0)
    );
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    state
        .fail_atlas_begin
        .replace(Some(RenderError::ContextLost));
    let error = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap_err();
    assert_eq!(error, RenderError::ContextLost.to_string());
    assert_eq!(
        state.analytic_glyph_draws.get(),
        1,
        "loss never falls back to analytic text"
    );
    assert!(!state.atlas_target_bound.get());
    drop(world);

    state.fail_atlas_begin.replace(None);
    recover_context(&mut renderer, &mut host, world_id, &surface_font());
    let pages = state.atlas_pages_created.get();
    let world = host.world_mut(world_id).unwrap();
    let recovered =
        present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (recovered.glyph_populates, recovered.gui_batches),
        (1, 1),
        "{recovered:?}"
    );
    assert_eq!(recovered.glyph_population_failures, 0);
    assert_eq!(recovered.glyph_pages, 1);
    assert_eq!(
        state.atlas_pages_created.get(),
        pages + 1,
        "a fresh page after recovery"
    );
    assert_eq!(state.analytic_glyph_draws.get(), 1);
}

#[test]
fn context_loss_during_gui_storage_write_reaches_recovery() {
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, _) = text_surface_scene(&mut host);
    let mut world = host.world_mut(world_id).unwrap();
    let first = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (first.glyph_misses, first.glyph_populates, first.glyph_pages),
        (1, 0, 0)
    );
    assert_eq!(state.analytic_glyph_draws.get(), 1);

    state
        .fail_gui_batch_write
        .replace(Some(RenderError::ContextLost));
    let error = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap_err();
    assert_eq!(error, RenderError::ContextLost.to_string());
    assert_eq!(state.analytic_glyph_draws.get(), 1);
    drop(world);

    state.fail_gui_batch_write.replace(None);
    recover_context(&mut renderer, &mut host, world_id, &surface_font());
    let mut world = host.world_mut(world_id).unwrap();
    let recovered = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(
        (recovered.glyph_populates, recovered.gui_batches),
        (1, 1),
        "{recovered:?}"
    );
    // One glyph record, the room its slot reserves to grow and room for appended work.
    assert_eq!(
        recovered.gui_resident_bytes as usize,
        (1 + 4 + 1) * std::mem::size_of::<ipp_render_gl::GuiGlyphRecord>()
    );
    let warm = present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((warm.uploaded_bytes, warm.gui_batches), (0, 1));
}

#[test]
fn recoverable_gui_storage_failure_skips_only_its_surface_and_backs_off() {
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, failing) = text_surface_scene(&mut host);
    let mut world = host.world_mut(world_id).unwrap();

    // A mesh and a second text Surface nearer the camera, which paints after the
    // failing Surface.
    renderable(&mut world, 41, 0.0);
    upload(&mut world, 41);
    drop(world);
    canvas::CanvasSurface::new(
        &mut host,
        world_id,
        1.0,
        canvas::glyph_run(&[0], [0.5, 0.5]),
    );
    let warm = (0..4)
        .map(|_| render_frame(&mut renderer, &mut host, world_id, 100, 100).unwrap())
        .last()
        .unwrap();
    assert_eq!(
        (warm.gui_batches, warm.failed_draw_calls),
        (2, 0),
        "{warm:?}"
    );
    assert_eq!(warm.uploaded_bytes, 0);
    let resident = warm.gui_resident_bytes;
    let analytic = state.analytic_glyph_draws.get();

    // Moving the first Surface's text rewrites its storage, which runs out of memory.
    failing.set_style(
        &mut host,
        ipp_core::components::CanvasStyle {
            x: 0.4,
            y: 0.5,
            ..Default::default()
        },
    );
    world = host.world_mut(world_id).unwrap();
    state
        .fail_gui_batch_write
        .replace(Some(RenderError::RenderDevice("out of memory".into())));
    state.surface_events.borrow_mut().clear();
    let meshes = state.mesh_draws.get();
    let failed = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!(failed.gui_batches, 1, "{failed:?}");
    assert_eq!(failed.failed_draw_calls, 1);
    assert_eq!(failed.draw_calls, warm.draw_calls);
    assert!(failed.gui_resident_bytes < resident);
    assert_eq!(state.mesh_draws.get(), meshes + 1);
    assert_eq!(state.analytic_glyph_draws.get(), analytic + 1);
    assert_eq!(
        state.surface_events.borrow().as_str(),
        "FGT",
        "the failing Surface's text draws analytically, then the next Surface draws"
    );

    // The failing Surface waits before retrying its allocation.
    let writes = state.gui_batch_writes.get();
    let waiting = present_world!(render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((waiting.gui_batches, waiting.failed_draw_calls), (1, 1));
    assert_eq!(state.gui_batch_writes.get(), writes);

    // Once the device recovers, a retry rebuilds the storage and draws from it.
    state.fail_gui_batch_write.replace(None);
    drop(world);
    let recovered = (0..8)
        .map(|_| render_frame(&mut renderer, &mut host, world_id, 100, 100).unwrap())
        .find(|stats| stats.gui_batches == 2)
        .expect("the Surface's storage is rebuilt");
    world = host.world_mut(world_id).unwrap();
    assert_eq!(recovered.failed_draw_calls, 0, "{recovered:?}");
    assert_eq!(recovered.gui_resident_bytes, resident);
    let analytic = state.analytic_glyph_draws.get();
    let warm = present_world!(finish; render_frame, &mut renderer, host, world, 100, 100).unwrap();
    assert_eq!((warm.gui_batches, warm.uploaded_bytes), (2, 0));
    assert_eq!(state.analytic_glyph_draws.get(), analytic);
}

/// Glyphs projected far above the atlas bands draw analytically.
const ANALYTIC_VIEWPORT: u32 = 1000;

#[test]
fn analytic_text_uploads_its_instances_once_and_draws_them_every_frame() {
    let ids: Vec<u32> = (0..4).collect();
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, _) =
        text_run_scene(&mut host, glyph_font(4, 1000, 1.0), &ids);
    canvas::set_viewport(&mut host, world_id, ANALYTIC_VIEWPORT, ANALYTIC_VIEWPORT);
    let mut world = host.world_mut(world_id).unwrap();
    let bytes = 4 * 16 * std::mem::size_of::<f32>() as u32;

    let cold = present_world!(
        render_frame,
        &mut renderer,
        host,
        world,
        ANALYTIC_VIEWPORT,
        ANALYTIC_VIEWPORT,
    )
    .unwrap();
    assert_eq!(state.analytic_glyph_draws.get(), 1, "{cold:?}");
    assert_eq!(state.analytic_glyph_uploads.get(), 1);
    assert_eq!(cold.analytic_glyph_resident_bytes, bytes);

    for frame in 2..5 {
        let idle = present_world!(
            render_frame,
            &mut renderer,
            host,
            world,
            ANALYTIC_VIEWPORT,
            ANALYTIC_VIEWPORT,
        )
        .unwrap();
        assert_eq!(idle.uploaded_bytes, 0, "{idle:?}");
        assert_eq!(idle.analytic_glyph_resident_bytes, bytes);
        assert_eq!(state.analytic_glyph_draws.get(), frame);
    }
    assert_eq!(state.analytic_glyph_uploads.get(), 1);
    assert_eq!(state.live_analytic_streams.get(), 1);
}

#[test]
fn adjacent_analytic_runs_share_a_draw_until_their_clips_or_layers_differ() {
    use ipp_core::components::CanvasStyle;

    let mut host = support::task_scheduler::host();
    let font = glyph_font(4, 1000, 1.0);
    let (mut renderer, state, world, panel) = text_run_scene(&mut host, font.clone(), &[0, 1]);
    let second = canvas::add_content(
        &mut host,
        panel.output,
        canvas::glyph_run(&[2, 3], [0.3, 0.5]),
    );
    resolve_text(&mut host, world, &font);

    let viewport = ANALYTIC_VIEWPORT;
    canvas::set_viewport(&mut host, world, viewport, viewport);
    let draw =
        |renderer: &mut RenderService<TestDevice>, host: &mut ipp_core::HostRuntime, expected| {
            let before = state.analytic_glyph_draws.get();
            let stats = render_frame(renderer, host, world, viewport, viewport).unwrap();
            assert_eq!(stats.failed_draw_calls, 0);
            assert_eq!(stats.analytic_glyph_resident_bytes, 4 * 64);
            assert_eq!(state.analytic_glyph_draws.get() - before, expected);
            assert_eq!(state.live_analytic_streams.get(), expected as i32);
        };

    draw(&mut renderer, &mut host, 1);
    draw(&mut renderer, &mut host, 1);
    assert_eq!(state.analytic_glyph_uploads.get(), 1);

    let style = CanvasStyle {
        x: 0.3,
        y: 0.5,
        ..Default::default()
    };
    let edit = |host: &mut ipp_core::HostRuntime, style| {
        canvas::apply(
            host,
            panel.output.world().id(),
            vec![Command::insert_value(
                EntityRef::Handle(second),
                ComponentValue::CanvasStyle(style),
            )],
        )
    };

    edit(
        &mut host,
        CanvasStyle {
            clipped: true,
            clip_min_x: -0.1,
            clip_min_y: -0.1,
            clip_max_x: 0.1,
            clip_max_y: 0.1,
            ..style
        },
    );
    draw(&mut renderer, &mut host, 2);
    edit(
        &mut host,
        CanvasStyle {
            layer: 1,
            ..style
        },
    );
    draw(&mut renderer, &mut host, 2);
    edit(&mut host, style);
    draw(&mut renderer, &mut host, 1);
}

#[test]
fn analytic_text_streams_release_with_their_surface_world_and_context() {
    let ids: Vec<u32> = (0..4).collect();
    let font = glyph_font(4, 1000, 1.0);
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world_id, entity) = text_run_scene(&mut host, font.clone(), &ids);
    canvas::set_viewport(&mut host, world_id, ANALYTIC_VIEWPORT, ANALYTIC_VIEWPORT);
    let mut world = host.world_mut(world_id).unwrap();
    present_world!(
        render_frame,
        &mut renderer,
        host,
        world,
        ANALYTIC_VIEWPORT,
        ANALYTIC_VIEWPORT,
    )
    .unwrap();
    assert_eq!(state.live_analytic_streams.get(), 1);
    drop(world);

    // Context loss releases the stream; the recovered frame uploads it again.
    recover_context(&mut renderer, &mut host, world_id, &font);
    assert_eq!(state.live_analytic_streams.get(), 0);
    let mut world = host.world_mut(world_id).unwrap();
    let recovered = present_world!(
        render_frame,
        &mut renderer,
        host,
        world,
        ANALYTIC_VIEWPORT,
        ANALYTIC_VIEWPORT,
    )
    .unwrap();
    assert_eq!(state.live_analytic_streams.get(), 1, "{recovered:?}");
    assert_eq!(state.analytic_glyph_uploads.get(), 2);

    // Deleting the Surface releases its stream at the end of the next frame.
    world
        .enqueue(ipp_core::Batch {
            id: world.tick() + 1,
            operations: vec![ipp_core::Command::Delete {
                entity: ipp_core::EntityRef::Handle(entity.anchor),
            }],
        })
        .unwrap();
    update(&mut world).unwrap();
    let removed = present_world!(
        render_frame,
        &mut renderer,
        host,
        world,
        ANALYTIC_VIEWPORT,
        ANALYTIC_VIEWPORT,
    )
    .unwrap();
    assert_eq!(state.live_analytic_streams.get(), 0);
    assert_eq!(removed.analytic_glyph_resident_bytes, 0);
    drop(world);

    // Forgetting a World releases every stream it still holds.
    let mut other_host = support::task_scheduler::host();
    let (mut other, other_state, other_id, other_surface) =
        text_run_scene(&mut other_host, font, &ids);
    canvas::set_viewport(
        &mut other_host,
        other_id,
        ANALYTIC_VIEWPORT,
        ANALYTIC_VIEWPORT,
    );
    let mut other_world = other_host.world_mut(other_id).unwrap();
    present_world!(
        render_frame,
        &mut other,
        other_host,
        other_world,
        ANALYTIC_VIEWPORT,
        ANALYTIC_VIEWPORT,
    )
    .unwrap();
    drop(other_world);
    assert_eq!(other_state.live_analytic_streams.get(), 1);
    other.forget_world(other_surface.output.world().id());
    assert_eq!(other_state.live_analytic_streams.get(), 0);
}

#[test]
fn font_curves_share_demand_across_worlds_and_recover_only_live_glyphs() {
    use ipp_core::services::asset_management::{AssetSource, formats::font::FONT_TYPE};

    let font = glyph_font(256, 1000, 1.0);
    let mut host = support::task_scheduler::host();
    let (mut renderer, state, world, first) = text_run_scene(&mut host, font.clone(), &[230]);
    let key = host
        .asset_resources()
        .find(&AssetSource {
            kind: FONT_TYPE,
            uri: "fixture:///font.ippf".into(),
            variant: 0,
        })
        .unwrap();
    let bytes = |host: &ipp_core::HostRuntime| {
        host.asset_resources()
            .get(key)
            .unwrap()
            .graphics_bytes()
            .unwrap()
    };

    let viewport = ANALYTIC_VIEWPORT;
    canvas::set_viewport(&mut host, world, viewport, viewport);
    let empty = bytes(&host);
    render_frame(&mut renderer, &mut host, world, viewport, viewport).unwrap();
    let one = bytes(&host);
    assert!(one > empty);
    assert_eq!(state.analytic_glyph_uploads.get(), 1);

    let second = canvas::CanvasSurface::new(
        &mut host,
        world,
        0.0,
        canvas::glyph_run(&[2, 230, 230], [0.5, 0.5]),
    );
    resolve_text(&mut host, world, &font);
    // A failed expansion leaves the first World drawable. The missing glyph
    // is reported and retried even if neither World changes its paint.
    state.fail_surface_path.set(true);
    let partial = render_frame(&mut renderer, &mut host, world, viewport, viewport).unwrap();
    assert!(partial.failed_draw_calls > 0);
    assert_eq!(bytes(&host), one);
    state.fail_surface_path.set(false);
    for _ in 0..4 {
        render_frame(&mut renderer, &mut host, world, viewport, viewport).unwrap();
    }
    let both = render_frame(&mut renderer, &mut host, world, viewport, viewport).unwrap();
    assert_eq!(both.failed_draw_calls, 0);
    assert_eq!(bytes(&host), 2 * one);
    let remapped = state.analytic_glyph_uploads.get();
    assert!(
        remapped >= 3,
        "the original high glyph needs its new offset"
    );
    render_frame(&mut renderer, &mut host, world, viewport, viewport).unwrap();
    assert_eq!(state.analytic_glyph_uploads.get(), remapped);

    renderer.forget_world(second.output.world().id());
    assert!(host.destroy_world(second.output.world().id()));
    assert_eq!(bytes(&host), one);

    recover_context(&mut renderer, &mut host, world, &font);
    assert_eq!(bytes(&host), empty);
    let recovered = render_frame(&mut renderer, &mut host, world, viewport, viewport).unwrap();
    assert_eq!(recovered.failed_draw_calls, 0);
    assert_eq!(bytes(&host), one);

    renderer.forget_world(first.output.world().id());
    assert_eq!(bytes(&host), 0);
}
