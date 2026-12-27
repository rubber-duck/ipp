//! Draw reused outlines before submitting the Canvas commands that sample them.
use super::{resources::Submission, *};
use crate::paths::PathPages;
use ipp_render_scene::glyph_images::{GlyphInstance, GlyphPass};

impl Device {
    pub(crate) fn rasterize_glyphs(
        &self,
        passes: &[GlyphPass<'_, PathPages>],
    ) -> Result<(), &'static str> {
        let backend = self.0.borrow();
        let commands = backend
            .queue
            .commandBuffer()
            .ok_or("No glyph command buffer")?;
        for page in passes {
            let pass = MTLRenderPassDescriptor::new();
            // SAFETY: Attachment zero is the pipeline's sole R8Unorm render target.
            let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
            color.setTexture(Some(page.page.texture()));
            color.setStoreAction(MTLStoreAction::Store);
            color.setLoadAction(if page.clear {
                MTLLoadAction::Clear
            } else {
                MTLLoadAction::Load
            });
            color.setClearColor(MTLClearColor {
                red: 0.,
                green: 0.,
                blue: 0.,
                alpha: 0.,
            });

            let encoder = commands
                .renderCommandEncoderWithDescriptor(&pass)
                .ok_or("No glyph encoder")?;
            encoder.setRenderPipelineState(&backend.glyphs);
            for (paths, range) in &page.draws {
                uploads::fragment(&encoder, 0, paths.buffer(), 0);
                let instances = &page.instances[range.start as usize..range.end as usize];
                for chunk in instances.chunks(uploads::INLINE_LIMIT / size_of::<GlyphInstance>()) {
                    uploads::inline(&encoder, true, 0, bytemuck::cast_slice(chunk));
                    // SAFETY: Each strip indexes one copied instance and four procedural
                    // corners. The command buffer retains the bound immutable paths.
                    unsafe {
                        encoder.drawPrimitives_vertexStart_vertexCount_instanceCount(
                            MTLPrimitiveType::TriangleStrip,
                            0,
                            4,
                            chunk.len(),
                        );
                    }
                }
            }
            encoder.endEncoding();
        }

        // The frame command buffer has not yet been enqueued on this queue.
        commands.commit();
        #[cfg(feature = "instrumentation")]
        backend.glyph_producer.replace(Some(commands.clone()));
        backend.submitted.borrow_mut().push_back(Submission {
            commands,
            uploads: Vec::new(),
        });
        Ok(())
    }
}
