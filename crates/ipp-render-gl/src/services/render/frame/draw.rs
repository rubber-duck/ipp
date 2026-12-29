//! Frame submission: program demand, draw preparation and debug drawing.

use super::super::assets::loaders::{GlMeshData, GlTextureData};
use super::super::canvas::draw::CanvasRedraw;
use super::super::materials::shader::RenderShaderConfig;
use super::super::outputs::scene::{RenderScene, SceneDebug, SceneItem};
use super::super::service::{BACKGROUND, prepared_model, prepared_normal};
use super::super::statistics::{RenderFrameSummary, RenderFrameWork};
use super::scratch::{RenderDrawItem as Item, RenderFrameScratch};
use crate::{RenderDevice, RenderError, RenderService};
use ipp_core::math;
use ipp_core::services::asset_management::AssetKey;
use ipp_render_scene::screen_damage::ScreenDamage;

impl<D: RenderDevice> RenderService<D> {
    /// Observe only requested exact outputs in an otherwise ordinary selected draw.
    pub fn draw_observed(
        &mut self,
        host: &ipp_core::HostRuntime,
        selection: ipp_core::OutputRef,
        publication: ipp_core::WorldPublicationId,
        viewport: ipp_core::WorldViewport,
        presentation_time: f64,
        outputs: &mut [ipp_core::OutputPublicationObservation],
    ) -> Result<RenderFrameSummary, RenderError> {
        self.inclusions.begin(outputs);
        let result = self.draw(host, selection, publication, viewport, presentation_time);
        let completed = result
            .as_ref()
            .is_ok_and(|summary| !summary.invalid_camera && summary.failed_draw_calls == 0);
        self.inclusions.finish(outputs, completed);
        result
    }

    /// Clear a root whose selected output is unavailable, without any World access.
    pub fn clear(
        &mut self,
        viewport: ipp_core::WorldViewport,
    ) -> Result<RenderFrameSummary, RenderError> {
        self.root_damage = None;
        if viewport.width == 0
            || viewport.height == 0
            || viewport.width > i32::MAX as u32
            || viewport.height > i32::MAX as u32
        {
            return Err(RenderError::InvalidViewport);
        }

        #[cfg(feature = "instrumentation")]
        self.gpu_begin_frame();
        #[cfg(feature = "instrumentation")]
        let _gpu_frame = self.gpu_scope(
            super::super::gpu_profiling::RenderGpuScope::Frame,
            None,
            None,
        );
        let result = (|| {
            self.statistics = Default::default();
            self.device
                .borrow_mut()
                .begin_frame(viewport.width, viewport.height, &BACKGROUND)?;
            self.device.borrow_mut().end_frame()?;
            Ok(RenderFrameSummary::default())
        })();
        #[cfg(feature = "instrumentation")]
        if matches!(result, Err(RenderError::ContextLost)) {
            self.gpu_context_lost();
        }
        #[cfg(feature = "instrumentation")]
        self.gpu_end_frame();
        result
    }

    /// Present the Host's current explicit root output publication and viewport.
    /// Mismatched viewports fail before GPU work; nested outputs use attachment authority.
    pub fn draw(
        &mut self,
        host: &ipp_core::HostRuntime,
        selection: ipp_core::OutputRef,
        publication: ipp_core::WorldPublicationId,
        viewport: ipp_core::WorldViewport,
        presentation_time: f64,
    ) -> Result<RenderFrameSummary, RenderError> {
        #[cfg(feature = "instrumentation")]
        let _profile_context = host.profile_scope();
        #[cfg(feature = "instrumentation")]
        let _draw_allocations = ipp_core::profiling::AllocationScope::render_draw();
        #[cfg(feature = "instrumentation")]
        let _cpu_trace = ipp_core::profiling::CpuTraceScope::new("RenderService.draw");
        #[cfg(feature = "instrumentation")]
        self.gpu_begin_frame();
        #[cfg(feature = "instrumentation")]
        let _gpu_frame = self.gpu_scope(
            super::super::gpu_profiling::RenderGpuScope::Frame,
            None,
            None,
        );
        let result = self.draw_contents(host, selection, publication, viewport, presentation_time);
        // Changed paths may be the last owner of their previous publication.
        // Give their replacement a chance to reuse storage before reclaiming it.
        self.generated_paths.retain_live_worlds(host);
        if result.is_err() {
            // This also covers errors in nested prepasses before begin_frame.
            // Deferred device errors cannot leave derived images reusable.
            self.finish_canvas_caches(false);
        }
        #[cfg(feature = "instrumentation")]
        if matches!(result, Err(RenderError::ContextLost)) {
            self.gpu_context_lost();
        }
        #[cfg(feature = "instrumentation")]
        self.gpu_end_frame();
        result
    }

    fn draw_contents(
        &mut self,
        host: &ipp_core::HostRuntime,
        selection: ipp_core::OutputRef,
        publication: ipp_core::WorldPublicationId,
        viewport: ipp_core::WorldViewport,
        presentation_time: f64,
    ) -> Result<RenderFrameSummary, RenderError> {
        let (width, height) = (viewport.width, viewport.height);
        // Consume on entry. Every early return, including a failed prepass,
        // makes the following presentation paint the entire target.
        let prior = self.root_damage.take();
        self.inclusions.reset_frame();
        self.generated_meshes.retain_live_worlds(host);
        self.plot_plane_caches.retain(|(world, _, _), cache| {
            host.world_fault(*world).is_ok() && cache.source.strong_count() != 0
        });
        if width == 0
            || height == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || !presentation_time.is_finite()
        {
            return Err(RenderError::InvalidViewport);
        }

        self.validate_catalog(host)?;
        let root = host
            .root_output(selection.world().id())
            .filter(|(current, _, completed)| *current == selection && *completed == publication);
        if root.is_some_and(|(_, current_viewport, _)| current_viewport != viewport) {
            return Err(RenderError::InvalidViewport);
        }

        self.statistics = Default::default();
        let available = root.ok_or(RenderError::UnavailableOutput).and_then(|_| {
            host.output(publication, selection)
                .ok_or(RenderError::UnavailableOutput)
        });
        self.fullscreen_camera = if available.is_ok() {
            super::super::outputs::fullscreen::select(host, selection, publication)?
        } else {
            None
        };
        if let Some(fullscreen) = self.fullscreen_camera
            && let Some((target, _, _)) = self.camera_targets.remove(&fullscreen.selection)
        {
            self.device.borrow_mut().delete_surface_cache_target(target);
        }
        let prepass = {
            self.camera_completed.clear();
            self.glyph_frame.clear();
            // One Host frame ages the shared atlas once, before every Canvas it presents
            // publishes demand.
            self.glyph_atlas.begin_frame();
            self.canvas_paints.begin_frame();
            if available.is_ok() {
                self.prepare_camera_children(
                    host,
                    selection,
                    publication,
                    viewport,
                    presentation_time,
                )?
            } else {
                RenderFrameWork::default()
            }
        };

        let (next_damage, repaint) = if self.retain_root_canvas
            && available.is_ok()
            && selection.kind() == ipp_core::OutputKind::Canvas
            && self.fullscreen_camera.is_none()
        {
            // Reject HTML and attachments. A changed size, output, resource
            // or paint dependency starts a fresh, complete target.
            ipp_render_scene::canvas::CanvasScene::new(host, selection, publication)
                .and_then(|scene| ScreenDamage::prepare(prior, host, scene, [width, height], None))
                .map(|(next, repaint)| (Some(next), repaint))
                .unwrap_or_default()
        } else {
            (None, None)
        };
        // An empty paint set is ambiguous for deleted content. Rebuild the
        // full image rather than treating it as a completed no-op.
        let repaint = repaint.filter(|region| !region.indices.is_empty());
        self.device.borrow_mut().begin_frame_region(
            width,
            height,
            &BACKGROUND,
            repaint.as_ref().map(|region| region.scissor),
        )?;
        let result = available.and_then(|_| {
            if selection.kind() == ipp_core::OutputKind::Canvas {
                let scene =
                    super::super::canvas::scene::CanvasScene::new(host, selection, publication)?;
                let [width, height] = scene.canvas.logical_extent;
                let mvp = super::super::canvas::layering::plane_matrix(
                    [-1.0, 1.0],
                    [2.0 / f64::from(width), -2.0 / f64::from(height)],
                )?;
                let mut work = prepass;
                if let Some(fullscreen) = self.fullscreen_camera {
                    let camera_scene = RenderScene::new(
                        host,
                        fullscreen.selection,
                        fullscreen.publication,
                        self.scene_pool.clone(),
                    )?;
                    self.debug.retain(&camera_scene.debug);
                    if let Ok(camera) = camera_scene.camera.prepare_for_extent(fullscreen.extent) {
                        work = self.draw_items(
                            &camera_scene,
                            Some(Ok(camera.view_projection)),
                            work,
                            viewport,
                            presentation_time,
                        )?;
                        self.inclusions
                            .record(fullscreen.selection, fullscreen.publication);
                    } else {
                        work.failed_draw();
                    }
                    // Scene depth must not reject the painter-ordered root GUI.
                    self.device.borrow_mut().clear_depth()?;
                }
                #[cfg(feature = "instrumentation")]
                let _gpu_canvas = self.gpu_scope(
                    super::super::gpu_profiling::RenderGpuScope::Canvas,
                    Some(selection.world()),
                    None,
                );
                self.draw_canvas_region(
                    &scene,
                    mvp,
                    scene.root_clip(),
                    1.0,
                    super::super::canvas::layering::CanvasLayering::FLAT,
                    viewport,
                    &mut work,
                    None,
                    repaint.as_ref().map(|region| CanvasRedraw {
                        clip: region
                            .logical_clip([width, height], [viewport.width, viewport.height]),
                        indices: Some(&region.indices),
                    }),
                )?;
                return Ok(work);
            }
            let scene = {
                #[cfg(feature = "instrumentation")]
                let _trace = ipp_core::profiling::CpuTraceScope::new("RenderService.scene");
                RenderScene::new(host, selection, publication, self.scene_pool.clone())?
            };
            self.debug.retain(&scene.debug);
            let camera = Some(
                scene
                    .camera
                    .prepare(width, height)
                    .map(|camera| camera.view_projection),
            );
            self.draw_items(&scene, camera, prepass, viewport, presentation_time)
        });
        let finish = self.device.borrow_mut().end_frame();
        #[cfg(feature = "instrumentation")]
        if matches!(result, Err(RenderError::ContextLost))
            || matches!(finish, Err(RenderError::ContextLost))
        {
            self.gpu_context_lost();
        }
        self.finish_canvas_caches(result.is_ok() && finish.is_ok());
        let mut work = result?;
        finish?;
        self.inclusions.record(selection, publication);
        work.statistics.uploaded_bytes = work
            .statistics
            .uploaded_bytes
            .saturating_add(self.uploads.take());
        self.publish_retained_surface_statistics(&mut work.statistics);

        // A newly visible or deferred glyph still needs its complete atlas
        // pass. Keep redrawing until this Canvas has a fully warmed frame.
        if work.summary.failed_draw_calls == 0 && self.root_paint_ready() {
            self.root_damage = next_damage;
        }

        self.statistics = work.statistics;
        Ok(work.summary)
    }

    pub(in crate::services::render) fn pose_data<'a>(
        &self,
        world: &'a RenderScene<'_>,
        item: &SceneItem<'_>,
    ) -> Result<Option<&'a GlMeshData<D>>, RenderError> {
        item.pose
            .map(|(key, _)| {
                world
                    .resource(AssetKey::from_u64(key.asset))
                    .and_then(|resource| resource.data()?.as_any().downcast_ref::<GlMeshData<D>>())
                    .ok_or(RenderError::MissingMesh)
            })
            .transpose()
    }

    pub(in crate::services::render) fn draw_items(
        &mut self,
        world: &RenderScene<'_>,
        camera: Option<Result<[f32; 16], ipp_core::ErrorReason>>,
        prepass: RenderFrameWork,
        viewport: ipp_core::WorldViewport,
        presentation_time: f64,
    ) -> Result<RenderFrameWork, RenderError> {
        let mut scratch = std::mem::take(&mut self.frame_scratch);
        let result = self.draw_prepared_items(
            world,
            camera,
            prepass,
            viewport,
            presentation_time,
            &mut scratch,
        );
        // Return capacity even after device errors; no borrowed data is retained.
        scratch.clear();
        self.frame_scratch = scratch;
        result
    }

    fn draw_prepared_items(
        &mut self,
        world: &RenderScene<'_>,
        camera: Option<Result<[f32; 16], ipp_core::ErrorReason>>,
        prepass: RenderFrameWork,
        viewport: ipp_core::WorldViewport,
        presentation_time: f64,
        scratch: &mut RenderFrameScratch,
    ) -> Result<RenderFrameWork, RenderError> {
        let items = &world.items;
        #[cfg(feature = "instrumentation")]
        let _cpu_trace = ipp_core::profiling::CpuTraceScope::new("RenderService.items");
        let view_projection = match camera {
            None => {
                self.clear_shadows();
                return Ok(RenderFrameWork::default());
            }
            Some(Ok(view_projection)) => view_projection,
            Some(Err(_)) => {
                // A host resize can make a previously usable projection exceed
                // f32 representation. Preserve the world and correlated replies.
                let mut work = RenderFrameWork::default();
                work.summary.invalid_camera = true;
                return Ok(work);
            }
        };
        if self.particle_quad.is_none()
            && items
                .iter()
                .any(|item| item.particle.is_some_and(|p| p.sprite))
        {
            self.particle_quad = Some(super::particles::quad(self.device.clone())?);
        }
        let camera_model = world
            .camera
            .pose
            .render_matrix()
            .map_err(|_| RenderError::InvalidTransform)?;
        let plot_planes = {
            #[cfg(feature = "instrumentation")]
            let _trace = ipp_core::profiling::CpuTraceScope::new("RenderService.plot-labels");
            let layout = self.plot_label_layouts.entry(world.selection).or_default();
            layout
                .frame(
                    &world.plot_planes,
                    camera_model,
                    view_projection,
                    viewport,
                    presentation_time,
                )
                .map_err(|_| RenderError::InvalidTransform)?
        };
        let frustum = ipp_core::systems::geometry::frustum_planes(view_projection);
        // Cache repaints ran before `begin_frame`; their draws count here.
        let mut stats = prepass;
        let customs = {
            #[cfg(feature = "instrumentation")]
            let _trace = ipp_core::profiling::CpuTraceScope::new("RenderService.materials");
            self.prepare_custom_materials(world, items)?
        };
        let shadow_capacity = ((self.device.borrow().shadow_map_limit()
            / super::super::lighting::lights::SHADOW_TILE_SIZE)
            .pow(2) as usize)
            .min(self.shadow_capacity_limit);
        let mut lighting = {
            #[cfg(feature = "instrumentation")]
            let _trace = ipp_core::profiling::CpuTraceScope::new("RenderService.lighting");
            self.light_selections
                .entry(world.selection)
                .or_default()
                .prepare(world, items, &customs, &frustum, shadow_capacity)?
        };
        let mut effects = false;
        let result = (|| {
            #[cfg(feature = "instrumentation")]
            let _trace = ipp_core::profiling::CpuTraceScope::new("RenderService.submit");
            self.prepare_shadow_storage(&mut lighting)?;
            self.light_selections
                .get_mut(&world.selection)
                .expect("prepared lighting")
                .assign_shadows(&mut lighting);
            stats.statistics.unshadowed_lights = stats.statistics.unshadowed_lights.saturating_add(
                lighting
                    .requested_shadows
                    .saturating_sub(lighting.shadows.len()) as u32,
            );
            if !lighting.shadows.is_empty() {
                #[cfg(feature = "instrumentation")]
                let _gpu_shadow = self.gpu_scope(
                    super::super::gpu_profiling::RenderGpuScope::Shadow,
                    Some(world.selection.world()),
                    None,
                );
                self.draw_shadow_map(world, items, &customs, &lighting, &mut stats, scratch)?;
            }

            let debug = &world.debug;
            super::draw_order::prepare(
                &mut scratch.draws,
                items,
                debug,
                &world.surfaces,
                &plot_planes,
                &customs,
                &lighting,
                &view_projection,
            );
            self.append_projected_draws(&mut scratch.draws, &world.surfaces, &view_projection);
            let projection = &world.camera.projection;
            if projection.bloom > 0.0 || projection.reflections > 0.0 {
                effects = self.device.borrow_mut().begin_camera_effects(
                    projection,
                    &view_projection,
                    &BACKGROUND,
                )?;
            }

            // Preserve the sorted transparent stream, including Surface patches
            // and particle groups. Mirrors reuse this publication and its poses.
            let reflect = effects && projection.reflections > 0.0;
            let split = if reflect {
                scratch.draws.partition_point(|draw| draw.phase < 2)
            } else {
                scratch.draws.len()
            };
            let (opaque, blended) = scratch.draws.split_at(split);
            let resolve = |draw: &super::scratch::RenderDraw| {
                draw.index
                    .resolve(items, debug, &world.surfaces, &plot_planes)
            };
            let mirrored = blended.iter().map(resolve).filter(|draw| {
                let Item::Visual(item) = draw else {
                    return false;
                };

                item.particle.is_none()
                    && item.custom_material
                    && item
                        .published
                        .custom
                        .as_ref()
                        .is_some_and(|m| m.reflection_y.is_some())
                    && customs.contains_key(&item.custom_material_key())
            });
            let mut draws = opaque
                .iter()
                .map(resolve)
                .chain(reflect.then_some(Item::BeginPlanarReflections))
                .chain(mirrored)
                .chain(reflect.then_some(Item::ResolveReflections))
                .chain(blended.iter().map(resolve))
                .peekable();
            #[cfg(feature = "instrumentation")]
            let _gpu_camera =
                self.gpu_camera_scope(world.selection.world(), !world.surfaces.is_empty());

            // Pass boundaries interrupt lookahead just like a change of material.
            let mut mirror = false;
            while let Some(item) = draws.next() {
                let item = match item {
                    Item::BeginPlanarReflections => {
                        self.device.borrow_mut().begin_planar_reflections()?;
                        mirror = true;
                        continue;
                    }
                    Item::ResolveReflections => {
                        self.device.borrow_mut().resolve_reflections()?;
                        mirror = false;
                        continue;
                    }
                    Item::Visual(item) => item,
                    Item::Debug(item) => {
                        self.device.borrow_mut().set_instances(&[])?;
                        self.device.borrow_mut().set_alpha_blend(false)?;
                        self.draw_debug(world, item, view_projection, &mut stats)?;
                        continue;
                    }
                    Item::PlotPlane(plane) => {
                        self.device.borrow_mut().set_instances(&[])?;
                        self.draw_plot_plane(world, plane, view_projection, &mut stats)?;
                        continue;
                    }
                    Item::SurfacePatch(surface, group, patch) => {
                        if !world.surface_visible(surface, &frustum) {
                            continue;
                        }
                        self.device.borrow_mut().set_instances(&[])?;
                        let patches = &mut scratch.patches;
                        patches.clear();
                        patches.push(patch);
                        // Consume only consecutive draws of the same image and shell:
                        // transparent entries from other surfaces retain their exact order.
                        while let Some(Item::SurfacePatch(next, next_group, next_patch)) =
                            draws.peek()
                        {
                            if next.entity != surface.entity || *next_group != group {
                                break;
                            }
                            patches.push(*next_patch);
                            draws.next();
                        }
                        self.draw_projected_patches(
                            world.host,
                            surface,
                            group,
                            patches,
                            &mut scratch.patch_ranges,
                            view_projection,
                            &mut stats,
                        )?;
                        continue;
                    }
                    Item::Surface(surface) => {
                        if !world.surface_visible(surface, &frustum) {
                            continue;
                        }
                        self.device.borrow_mut().set_instances(&[])?;
                        self.draw_output_surface(
                            world.host,
                            surface,
                            world.camera,
                            view_projection,
                            viewport,
                            &mut stats,
                        )?;
                        continue;
                    }
                };
                let draw_lighting = lighting.draws.get(&item.entity);
                let custom = customs
                    .get(&item.custom_material_key())
                    .filter(|_| item.custom_material);
                let instances = {
                    scratch.instances.clear();
                    if item.particle.is_some() {
                        scratch
                            .instances
                            .push(super::particles::instance(item, camera_model));
                        while let Some(Item::Visual(next)) = draws.peek() {
                            if next.entity != item.entity || next.particle.is_none() {
                                break;
                            }
                            scratch
                                .instances
                                .push(super::particles::instance(next, camera_model));
                            draws.next();
                        }
                    }
                    &scratch.instances
                };
                self.device.borrow_mut().set_instances(instances)?;
                let model = prepared_model(item);
                let instance_count = instances.len().max(1) as u32;
                if !mirror
                    && !custom.is_some_and(|m| m.custom_vertex && !m.material.conservative_bounds)
                    && {
                        if item.particle.is_some() {
                            !super::particles::visible(world, item, instances, &frustum)
                        } else {
                            !draw_lighting.map_or_else(
                                || {
                                    if lighting.batched {
                                        lighting.visibility.matches(item.entity, 0)
                                    } else {
                                        world.visible(item.entity, &frustum)
                                    }
                                },
                                |draw| draw.visible,
                            )
                        }
                    }
                {
                    continue;
                }
                let derived = if let Some((target, mesh)) = item.derived {
                    let (data, uploaded) = self.generated_meshes.get(
                        (
                            item.entity.world,
                            target,
                            item.mesh.variant,
                            mesh.variant,
                            custom.is_some(),
                        ),
                        &mesh.geometry,
                        mesh.mesh_index,
                    )?;
                    stats.uploaded(uploaded);
                    let projection = super::draw_order::blended(item, custom)
                        .then(|| math::multiply(view_projection, *model));
                    stats.uploaded(self.generated_meshes.order(
                        (
                            item.entity.world,
                            target,
                            item.mesh.variant,
                            mesh.variant,
                            custom.is_some(),
                        ),
                        projection,
                    )?);
                    Some(data)
                } else {
                    None
                };
                let data = derived.as_deref().or_else(|| {
                    world
                        .resource(AssetKey::from_u64(item.mesh.asset))
                        .and_then(|r| r.data()?.as_any().downcast_ref::<GlMeshData<D>>())
                });
                let data = if item.particle.is_some_and(|p| p.sprite) {
                    self.particle_quad.as_ref()
                } else {
                    data
                };
                let Some(data) = data else {
                    stats.failed_draw();
                    continue;
                };
                let asset = &data.mesh;
                let target = self.pose_data(world, item)?;
                let target_gpu = match target {
                    Some(target) => {
                        let Some(gpu) = target.gpu()? else {
                            stats.failed_draw();
                            continue;
                        };
                        Some(gpu)
                    }
                    None => None,
                };
                let Some(gpu) = data.gpu()? else {
                    stats.failed_draw();
                    continue;
                };

                if let Some(custom) = custom {
                    self.upload_custom_material(world, custom, false)?;
                    let program = Self::custom_program(world, custom.key, false)?;
                    self.device
                        .borrow_mut()
                        .set_alpha_blend(custom.material.alpha_mode == 2)?;
                    if item.skinned
                        && let Some(palette) = item.published.palette.as_deref()
                    {
                        self.device
                            .borrow_mut()
                            .set_skin_palette(program, palette)?;
                    }
                    let normal = prepared_normal(item)?;
                    let frame = draw_lighting.map_or(&lighting.unlit, |draw| &draw.frame);
                    self.device.borrow_mut().set_lighting(
                        program,
                        model,
                        normal,
                        &[0.0, 0.0, f32::from(custom.material.receives_shadows)],
                        frame,
                    )?;
                    if custom.material.receives_light
                        && custom.material.receives_shadows
                        && let Some(map) = &self.shadow_map
                    {
                        self.device.borrow_mut().bind_shadow(program, map, frame)?;
                    }
                    let mut clip = view_projection;
                    if mirror {
                        let local = item
                            .published
                            .custom
                            .as_ref()
                            .and_then(|m| m.reflection_y)
                            .expect("filtered planar material");
                        let y = model[13] + model[5] * local;
                        if !y.is_finite() {
                            continue;
                        }

                        // Postmultiply by reflection about World Y = y. This
                        // preserves authored vertex deformation and reverses winding.
                        for row in 0..4 {
                            clip[12 + row] += 2.0 * y * clip[4 + row];
                            clip[4 + row] = -clip[4 + row];
                        }
                        self.device.borrow_mut().set_reflection_plane(program, y)?;
                    }
                    self.device.borrow_mut().draw(
                        program,
                        &gpu,
                        &math::multiply(clip, *model),
                        &[1.0; 3],
                        target_gpu
                            .as_deref()
                            .zip(item.pose.map(|(_, weight)| weight)),
                        None,
                    )?;
                    stats.draw((asset.index_count() / 3) as u32 * instance_count);
                    continue;
                }
                self.device.borrow_mut().set_alpha_blend(false)?;
                if let Some(p) = item.particle.filter(|p| p.sprite) {
                    self.device.borrow_mut().set_alpha_blend(true)?;
                    self.device.borrow_mut().set_additive(p.additive)?;
                }

                let texture = item
                    .texture
                    .map(|key| {
                        world
                            .resource(AssetKey::from_u64(key.asset))
                            .and_then(|resource| {
                                resource.data()?.as_any().downcast_ref::<GlTextureData<D>>()
                            })
                            .and_then(|data| data.gpu.as_ref())
                            .ok_or(RenderError::MissingTexture)
                    })
                    .transpose();
                let texture = match texture {
                    Ok(texture) => texture,
                    Err(_) => {
                        stats.failed_draw();
                        continue;
                    }
                };

                let config = super::draw_order::builtin_config(
                    item,
                    draw_lighting.is_some_and(|draw| draw.frame.shadow_count > 0),
                );
                let palette = item
                    .skinned
                    .then_some(item.published.palette.as_deref())
                    .flatten();
                let Some(program) = self.builtin_program(world, config, false) else {
                    stats.failed_draw();
                    continue;
                };

                if let Some(palette) = palette {
                    self.device
                        .borrow_mut()
                        .set_skin_palette(program, palette)?;
                }
                let opacity = item.derived.map_or(1.0, |(_, mesh)| {
                    mesh.geometry.meshes[mesh.mesh_index].color[3]
                });
                if opacity == 0.0 {
                    continue;
                }
                self.device
                    .borrow_mut()
                    .set_mesh_opacity(program, opacity)?;
                if opacity < 1.0 {
                    self.device.borrow_mut().set_alpha_blend(true)?;
                }
                let mvp = math::multiply(view_projection, *model);
                let material = [item.material.r, item.material.g, item.material.b];
                if let Some(material) = item.pbr {
                    let frame = &draw_lighting.expect("prepared lit draw").frame;
                    let normal = if item.normals {
                        prepared_normal(item)?
                    } else {
                        &[0.0; 16]
                    };
                    self.device.borrow_mut().set_lighting(
                        program,
                        model,
                        normal,
                        &[
                            material.metallic,
                            material.roughness,
                            f32::from(material.receive_shadows),
                        ],
                        frame,
                    )?;
                    if let Some(map) = self.shadow_map.as_ref() {
                        self.device.borrow_mut().bind_shadow(program, map, frame)?;
                    }
                }
                self.device.borrow_mut().draw(
                    program,
                    &gpu,
                    &mvp,
                    &material,
                    target_gpu
                        .as_deref()
                        .zip(item.pose.map(|(_, weight)| weight)),
                    texture,
                )?;
                stats.draw((asset.index_count() / 3) as u32 * instance_count);
            }

            Ok(stats)
        })();
        let finish = if effects {
            self.device.borrow_mut().end_camera_effects(result.is_ok())
        } else {
            Ok(())
        };

        self.light_selections
            .get_mut(&world.selection)
            .expect("prepared lighting")
            .recycle(lighting);
        self.custom_materials = customs;
        result.and_then(|stats| finish.map(|()| stats))
    }

    fn draw_debug(
        &mut self,
        world: &RenderScene<'_>,
        item: &SceneDebug,
        view_projection: [f32; 16],
        stats: &mut RenderFrameWork,
    ) -> Result<(), RenderError> {
        let config = RenderShaderConfig::default().with_debug_geometry(true);
        let Some(program) = self.builtin_program(world, config, false) else {
            stats.failed_draw();
            return Ok(());
        };
        let (mesh, uploaded) = self.debug.get(&item.geometry)?;
        let Some(mesh) = mesh else {
            stats.failed_draw();
            return Ok(());
        };
        let mvp = math::multiply(view_projection, item.model);
        self.device.borrow_mut().draw(
            program,
            mesh.gpu.as_ref().expect("live private mesh"),
            &mvp,
            &item.color,
            None,
            None,
        )?;
        stats.uploaded(uploaded);
        stats.draw(mesh.triangles);
        Ok(())
    }
}
