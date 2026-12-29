use super::{
    canvas::{Batch, CanvasScratch, Recording},
    pipelines::{PLOT_ALPHA, PLOT_OPAQUE, SPRITE_ADDITIVE, SPRITE_ALPHA},
    readback::Readback,
    resources::{Submission, command_error},
    uploads::{self, Uploads},
    *,
};
use crate::{analytic_surface::AnalyticMapping, lighting::Lighting};
use ipp_render_scene::statistics::RenderStatistics;
use objc2_quartz_core::CAMetalDrawable;
use std::ptr::NonNull;

pub(crate) struct FrameWork {
    #[cfg(feature = "instrumentation")]
    pub(crate) gpu: gpu_timing::GpuResults,
    pub(crate) readback_ms: Option<f64>,
    pub(crate) merged: u32,
    pub(crate) mask_draws: u32,
    pub(crate) mask_triangles: u32,
    pub(crate) statistics: RenderStatistics,
}

pub(crate) struct Frame {
    #[cfg(feature = "instrumentation")]
    pub(super) timing: gpu_timing::FrameTiming,
    #[cfg(feature = "instrumentation")]
    encoding: ipp_core::profiling::CpuTraceScope,
    pub(crate) statistics: RenderStatistics,
    pub(super) dev: Rc<Backend>,
    pub(super) cmd: Gpu<dyn MTLCommandBuffer>,
    pub(super) encoder: Option<Gpu<dyn MTLRenderCommandEncoder>>,
    root: Target,
    pub(crate) target_size: [u32; 2],
    pub(super) is_root: bool,
    pub(super) layered: bool,
    shadow_pass: bool,
    pub(super) state: Option<(usize, usize)>,
    pub(super) batch: Batch,
    pub(super) path_masks: super::path_masks::PathMasks,
    pub(crate) canvas_vertices: Vec<CanvasVertex>,
    pub(super) recording: Option<Recording>,
    pub(super) columns: Option<Buffer>,
    pub(super) uploads: Uploads,
    pub(super) merged: u32,
    pub(super) failed: bool,
}

impl Frame {
    pub(super) fn new(dev: Rc<Backend>) -> Result<Self, String> {
        dev.retire(false)?;
        let root = dev
            .root
            .borrow()
            .clone()
            .ok_or("Metal viewport not configured")?;
        let cmd = dev.queue.commandBuffer().ok_or("No Metal command buffer")?;
        #[cfg(feature = "instrumentation")]
        {
            cmd.setLabel(Some(objc2_foundation::ns_string!("IPP root output")));
            dev.glyph_producer.take();
        }
        let mut path_masks = std::mem::take(&mut *dev.path_masks.borrow_mut());
        path_masks.begin(root.size);
        let (batch, canvas_vertices) = dev.canvas_scratch.take().begin();

        Ok(Self {
            #[cfg(feature = "instrumentation")]
            encoding: ipp_core::profiling::CpuTraceScope::new("MetalRenderService.encode"),
            #[cfg(feature = "instrumentation")]
            timing: Default::default(),
            statistics: RenderStatistics::default(),
            path_masks,
            dev,
            target_size: root.size,
            root,
            cmd,
            encoder: None,
            is_root: false,
            layered: false,
            shadow_pass: false,
            state: None,
            batch,
            canvas_vertices,
            recording: None,
            columns: None,
            uploads: Default::default(),
            merged: 0,
            failed: false,
        })
    }

    fn close_pass(&mut self) -> bool {
        let ok = self.flush();
        if let Some(e) = self.encoder.take() {
            e.endEncoding();
        }
        self.state = None;
        ok
    }

    pub(crate) fn presentation_extent(&self) -> Option<[u32; 2]> {
        self.is_root.then_some(self.root.size)
    }

    pub(crate) fn pass(
        &mut self,
        target: Option<&Target>,
        background: [f32; 4],
        lighting: Option<&Lighting>,
        shadow: Option<&Object>,
    ) -> bool {
        self.render_pass(target, background, lighting, shadow, None)
    }

    pub(crate) fn repaint_canvas(
        &mut self,
        target: &Target,
        lighting: &Lighting,
        rect: [u32; 4],
    ) -> bool {
        self.render_pass(Some(target), [0.; 4], Some(lighting), None, Some(rect))
    }

    pub(crate) fn render_pass(
        &mut self,
        target: Option<&Target>,
        bg: [f32; 4],
        lights: Option<&Lighting>,
        shadow: Option<&Object>,
        damage: Option<[u32; 4]>,
    ) -> bool {
        if !self.close_pass() {
            return false;
        }
        self.is_root = target.is_none();
        let t = target.unwrap_or(&self.root);
        self.target_size = t.size;
        self.layered = t.layered();
        self.shadow_pass = false;
        let pass = MTLRenderPassDescriptor::new();
        // SAFETY: The attachments match the dimensions and formats used to create the pipelines.
        unsafe {
            let c = pass.colorAttachments().objectAtIndexedSubscript(0);
            c.setTexture(Some(&t.color));
            c.setLoadAction(if damage.is_some() {
                MTLLoadAction::Load
            } else {
                MTLLoadAction::Clear
            });
            c.setStoreAction(MTLStoreAction::Store);
            c.setClearColor(MTLClearColor {
                red: bg[0] as f64,
                green: bg[1] as f64,
                blue: bg[2] as f64,
                alpha: bg[3] as f64,
            });
            if let Some(owner) = &t.owner {
                let c = pass.colorAttachments().objectAtIndexedSubscript(1);
                c.setTexture(Some(owner));
                c.setLoadAction(MTLLoadAction::Clear);
                c.setStoreAction(MTLStoreAction::Store);
                c.setClearColor(MTLClearColor {
                    red: 0.,
                    green: 0.,
                    blue: 0.,
                    alpha: 0.,
                });
            }
        }
        let depth = pass.depthAttachment();
        depth.setTexture(Some(&t.depth));
        depth.setLoadAction(MTLLoadAction::Clear);
        depth.setStoreAction(MTLStoreAction::DontCare);
        depth.setClearDepth(1.);
        #[cfg(feature = "instrumentation")]
        self.timing.attach(&pass, crate::MetalGpuScope::Canvas);
        let Some(e) = self.cmd.renderCommandEncoderWithDescriptor(&pass) else {
            return false;
        };
        e.setDepthStencilState(Some(&self.dev.depth[0]));
        e.setFrontFacingWinding(MTLWinding::CounterClockwise);
        e.setCullMode(MTLCullMode::Back);
        self.dev.inline(
            &e,
            false,
            0,
            bytemuck::bytes_of(lights.unwrap_or(&Lighting::default())),
        );
        uploads::texture(&e, 1, shadow.map_or(&self.dev.empty_depth, Object::texture));
        if let Some([x, y, w, h]) = damage {
            e.setScissorRect(MTLScissorRect {
                x: x as usize,
                y: y as usize,
                width: w as usize,
                height: h as usize,
            });
            e.setRenderPipelineState(if self.is_root {
                &self.dev.clear_root
            } else {
                &self.dev.clear
            });
            self.dev.inline(&e, false, 1, bytemuck::bytes_of(&bg));
            e.setDepthStencilState(Some(&self.dev.depth[2]));
            e.setCullMode(MTLCullMode::None);
            // SAFETY: The clear shader synthesizes a full-screen triangle from three vertex IDs.
            unsafe { e.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3) };
        }
        self.encoder = Some(e);
        true
    }

    pub(crate) fn shadow(&mut self, texture: &Object) -> bool {
        if !self.close_pass() {
            return false;
        }
        self.is_root = false;
        self.layered = false;
        self.shadow_pass = true;
        let pass = MTLRenderPassDescriptor::new();
        let depth = pass.depthAttachment();
        depth.setTexture(Some(texture.texture()));
        depth.setLoadAction(MTLLoadAction::Clear);
        depth.setStoreAction(MTLStoreAction::Store);
        depth.setClearDepth(1.);
        #[cfg(feature = "instrumentation")]
        self.timing.attach(&pass, crate::MetalGpuScope::Shadow);
        let Some(e) = self.cmd.renderCommandEncoderWithDescriptor(&pass) else {
            return false;
        };
        e.setDepthStencilState(Some(&self.dev.depth[0]));
        e.setFrontFacingWinding(MTLWinding::CounterClockwise);
        e.setCullMode(MTLCullMode::Back);
        self.encoder = Some(e);
        true
    }

    pub(crate) fn shadow_tile(&mut self, x: u32, y: u32, size: u32) {
        let e = self.encoder.as_ref().unwrap();
        e.setViewport(MTLViewport {
            originX: x as f64,
            originY: y as f64,
            width: size as f64,
            height: size as f64,
            znear: 0.,
            zfar: 1.,
        });
        e.setScissorRect(MTLScissorRect {
            x: x as usize,
            y: y as usize,
            width: size as usize,
            height: size as usize,
        });
    }

    pub(crate) fn lighting(&mut self, lights: &Lighting) {
        if self.flush() {
            self.dev.inline(
                self.encoder.as_ref().unwrap(),
                false,
                0,
                bytemuck::bytes_of(lights),
            )
        }
    }

    pub(crate) fn canvas_columns(&mut self, maps: &[AnalyticMapping], extent: [u32; 2]) -> bool {
        let raw = bytemuck::cast_slice::<_, u8>(maps);
        if maps.is_empty()
            || extent.contains(&0)
            || raw.len() > uploads::INLINE_LIMIT
            || !self.flush()
        {
            return false;
        }
        let mut cache = self.dev.maps.borrow_mut();
        for entry in cache.iter_mut().rev() {
            if entry.extent != extent || entry.mappings != maps {
                continue;
            }
            if entry
                .producer
                .as_ref()
                .is_some_and(|cmd| cmd.status() != MTLCommandBufferStatus::Completed)
            {
                continue;
            }
            // Once ready, the cache owns the column buffer independently of its producer.
            entry.producer = None;
            self.columns = Some(entry.buffer.clone());
            return true;
        }
        let mut prev = self.dev.previous.borrow_mut();
        if prev.1 != extent || prev.0 != maps {
            prev.0.clear();
            prev.0.extend_from_slice(maps);
            prev.1 = extent;
            return false;
        }
        let stride = extent[0] as usize + 2;
        let Some(b) = self.dev.gpu.newBufferWithLength_options(
            64 * stride * maps.len(),
            MTLResourceOptions::StorageModePrivate,
        ) else {
            return false;
        };
        if let Some(e) = self.encoder.take() {
            e.endEncoding();
        }
        let Some(e) = self.cmd.computeCommandEncoder() else {
            return false;
        };
        #[cfg(feature = "instrumentation")]
        e.setLabel(Some(objc2_foundation::ns_string!("IPP cylinder columns")));
        e.setComputePipelineState(&self.dev.columns);
        // SAFETY: Uniforms are copied immediately. Buffer capacity covers every dispatched column and mapping.
        unsafe {
            e.setBytes_length_atIndex(NonNull::from_ref(&raw[0]).cast(), raw.len(), 0);
            e.setBuffer_offset_atIndex(Some(&b), 0, 1);
            e.setBytes_length_atIndex(NonNull::from_ref(&extent).cast(), 8, 2);
        }
        self.dev.uploaded.add(raw.len() + size_of_val(&extent));
        e.dispatchThreads_threadsPerThreadgroup(
            MTLSize {
                width: stride,
                height: maps.len(),
                depth: 1,
            },
            MTLSize {
                width: self.dev.columns.threadExecutionWidth(),
                height: 1,
                depth: 1,
            },
        );
        e.endEncoding();
        if cache.len() == 4 {
            cache.pop_front();
        }
        cache.push_back(super::resources::ColumnMap {
            mappings: maps.to_vec(),
            extent,
            buffer: b.clone(),
            producer: Some(self.cmd.clone()),
        });
        self.columns = Some(b);
        true
    }

    pub(crate) fn sprites(
        &mut self,
        view: &crate::particles::SpriteView,
        sprites: &[crate::particles::Sprite],
        texture: Option<&Object>,
        additive: bool,
    ) -> bool {
        if !self.flush() {
            return false;
        }
        let bytes = bytemuck::cast_slice(sprites);
        let Some((buffer, offset)) = self.uploads.reserve(&self.dev, bytes.len()) else {
            return false;
        };
        self.dev.write(&buffer, offset, bytes);
        let mode = if additive {
            SPRITE_ADDITIVE
        } else {
            SPRITE_ALPHA
        };
        let pipeline = self.dev.programs.get(mode, self.is_root);
        let e = self.encoder.as_ref().unwrap();
        e.setRenderPipelineState(pipeline);
        e.setDepthStencilState(Some(&self.dev.depth[1]));
        e.setCullMode(MTLCullMode::Back);
        self.state = Some((mode, Retained::as_ptr(pipeline) as usize));
        uploads::vertex(e, 0, &buffer, offset);
        self.dev.inline(e, true, 1, bytemuck::bytes_of(view));
        uploads::texture(e, 0, texture.map_or(&self.dev.white, Object::texture));
        // SAFETY: Four procedural corners index one uploaded instance per sprite. The
        // frame retains the upload range until this command buffer finishes.
        unsafe {
            e.drawPrimitives_vertexStart_vertexCount_instanceCount(
                MTLPrimitiveType::TriangleStrip,
                0,
                4,
                sprites.len(),
            );
        }
        true
    }

    pub(crate) fn draw(
        &mut self,
        streams: MeshStreams<'_>,
        texture: Option<&Object>,
        materials: &[Material],
        blend: Blend,
        custom: Option<MeshParameters<'_>>,
    ) -> bool {
        if !self.flush() {
            return false;
        }
        let e = self.encoder.as_ref().unwrap();
        if materials.is_empty()
            || materials.len() > Material::MAX_INSTANCES
            || streams.joints.is_empty()
            || custom.as_ref().is_some_and(|draw| {
                draw.textures.len() > 8 || size_of_val(draw.values) > uploads::INLINE_LIMIT
            })
        {
            return false;
        }
        let prog = custom.as_ref().map(|p| p.program.program());
        let p = prog.map_or(&self.dev.programs, Rc::as_ref);
        let mode = blend as usize;
        // The pipeline stays alive through the command buffer even if a shader asset is released.
        let pipeline = if self.shadow_pass {
            p.shadow
                .as_ref()
                .unwrap_or_else(|| self.dev.programs.shadow.as_ref().unwrap())
        } else {
            p.get(
                if prog.is_some() {
                    mode.min(1)
                } else if materials[0].options[1] == -1.0 {
                    if blend == Blend::Opaque {
                        PLOT_OPAQUE
                    } else {
                        PLOT_ALPHA
                    }
                } else {
                    mode
                },
                self.is_root,
            )
        };
        let state = (mode, Retained::as_ptr(pipeline) as usize);
        if self.state != Some(state) {
            e.setRenderPipelineState(pipeline);
            e.setDepthStencilState(Some(
                &self.dev.depth[usize::from(!self.shadow_pass && mode != 0)],
            ));
            e.setCullMode(MTLCullMode::Back);
            self.state = Some(state);
        }
        let mesh = streams.mesh;
        uploads::vertex(e, 0, mesh.vertices.buffer(), 0);
        uploads::vertex(e, 2, streams.pose.unwrap_or(mesh).vertices.buffer(), 0);
        for (slot, bytes) in [
            (1, bytemuck::cast_slice::<_, u8>(materials)),
            (3, bytemuck::cast_slice(streams.joints)),
        ] {
            if bytes.len() > uploads::INLINE_LIMIT {
                let Some((b, offset)) = self.uploads.reserve(&self.dev, bytes.len()) else {
                    return false;
                };
                self.dev.write(&b, offset, bytes);
                uploads::vertex(e, slot, &b, offset);
            } else {
                self.dev.inline(e, true, slot, bytes)
            }
        }
        if !self.shadow_pass {
            uploads::texture(e, 0, texture.map_or(&self.dev.white, Object::texture));
        }
        if let Some(c) = custom {
            if self.shadow_pass {
                uploads::texture(e, 1, &self.dev.empty_depth);
            }
            let bytes = bytemuck::cast_slice(if c.values.is_empty() {
                &[[0u32; 4]]
            } else {
                c.values
            });
            self.dev.inline(e, true, 4, bytes);
            self.dev.inline(e, false, 4, bytes);
            for (i, t) in c.textures.iter().enumerate() {
                // SAFETY: Each declared material slot refers to a live Metal texture from this device.
                unsafe { e.setVertexTexture_atIndex(Some(t.texture()), i + 2) };
                uploads::texture(e, i + 2, t.texture());
            }
        }
        // SAFETY: Mesh upload validates indices and vertex ranges. The instance range exactly matches the material records.
        unsafe {
            if let Some(idx) = &mesh.indices {
                e.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount(
                    MTLPrimitiveType::Triangle,
                    mesh.count,
                    MTLIndexType::UInt16,
                    idx.buffer(),
                    0,
                    materials.len(),
                )
            } else {
                e.drawPrimitives_vertexStart_vertexCount_instanceCount(
                    MTLPrimitiveType::Triangle,
                    0,
                    mesh.count,
                    materials.len(),
                )
            }
        }
        true
    }

    fn present_layer(&mut self) -> Result<(), String> {
        let layer = self.dev.layer.borrow();
        let Some((layer, pipeline)) = layer.as_ref() else {
            return Ok(());
        };
        let Some(drawable) = layer.nextDrawable() else {
            // Drawable starvation is transient. The root frame and any readback still complete.
            return Ok(());
        };
        let pass = MTLRenderPassDescriptor::new();
        // SAFETY: This pipeline draws to one BGRA8 sRGB attachment owned by the acquired drawable.
        let c = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        c.setTexture(Some(&drawable.texture()));
        c.setLoadAction(MTLLoadAction::DontCare);
        c.setStoreAction(MTLStoreAction::Store);
        #[cfg(feature = "instrumentation")]
        self.timing.attach(&pass, crate::MetalGpuScope::Composite);
        let e = self
            .cmd
            .renderCommandEncoderWithDescriptor(&pass)
            .ok_or("No drawable encoder")?;
        e.setRenderPipelineState(pipeline);
        uploads::texture(&e, 0, &self.root.color);
        // SAFETY: Three procedural vertices cover the drawable. The root texture is shader-readable.
        unsafe { e.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3) };
        e.endEncoding();
        self.cmd
            .presentDrawable(ProtocolObject::from_ref(&*drawable));
        Ok(())
    }

    pub(crate) fn finish(mut self, capture: Option<&mut [u8]>) -> Result<FrameWork, String> {
        if !self.close_pass() {
            return Err("Could not encode Metal Canvas batch".into());
        }
        let (mask_draws, mask_triangles) = self.path_masks.finish(
            &self.dev,
            &self.cmd,
            &self.root,
            #[cfg(feature = "instrumentation")]
            &mut self.timing,
        );
        let readback = capture
            .map(|pixels| {
                Readback::encode(
                    &self.dev,
                    &self.cmd,
                    &self.root,
                    [0; 2],
                    self.root.size,
                    pixels,
                )
            })
            .transpose()?;
        self.present_layer()?;
        #[cfg(feature = "instrumentation")]
        drop(self.encoding);

        self.dev.retire(true)?;
        #[cfg(feature = "instrumentation")]
        let start = self.timing.start(&self.dev.gpu);
        {
            #[cfg(feature = "instrumentation")]
            let _commit = ipp_core::profiling::CpuTraceScope::new("MetalRenderService.commit");
            self.cmd.commit();
        }

        let mut readback_ms = None;
        let started = readback.is_some().then(std::time::Instant::now);
        #[cfg(feature = "instrumentation")]
        let timed = self.timing.enabled();
        #[cfg(not(feature = "instrumentation"))]
        let timed = false;
        if readback.is_some() || timed {
            {
                #[cfg(feature = "instrumentation")]
                let _wait = ipp_core::profiling::CpuTraceScope::new(
                    "MetalRenderService.wait_for_completion",
                );
                self.cmd.waitUntilCompleted();
            }
            self.dev.retire(false)?;
            if self.cmd.status() != MTLCommandBufferStatus::Completed {
                return Err(command_error(&self.cmd));
            }
            #[cfg(feature = "instrumentation")]
            self.timing.resolve(
                &self.dev.gpu,
                &self.cmd,
                self.dev.glyph_producer.take().as_ref(),
                start,
            );
            if let Some(readback) = readback {
                readback.copy_completed()?;
                readback_ms = started.map(|start| start.elapsed().as_secs_f64() * 1_000.0);
            }
            self.dev.recycle(self.uploads.used);
        } else {
            self.dev.submitted.borrow_mut().push_back(Submission {
                commands: self.cmd,
                uploads: self.uploads.used,
            });
        }

        // Inline bytes and shared-buffer ranges have already been copied.
        // Submitted GPU uploads remain owned by the command buffer retirement path.
        self.dev
            .canvas_scratch
            .set(CanvasScratch::finish(self.batch, self.canvas_vertices));
        *self.dev.path_masks.borrow_mut() = self.path_masks;

        self.statistics.uploaded_bytes = self.dev.uploaded.take();
        Ok(FrameWork {
            #[cfg(feature = "instrumentation")]
            gpu: self.timing.results,
            readback_ms,
            merged: self.merged,
            mask_draws,
            mask_triangles,
            statistics: self.statistics,
        })
    }
}
