use ipp_render_scene::glyph_atlas::{ATLAS_PAGE_SIZE, GlyphDevice};
use ipp_render_scene::glyph_images::GlyphPass;

use std::rc::Rc;

use crate::device::{Device, Object};

pub(super) type PathCache = ipp_render_scene::path_cache::PathCache<PathPages>;

#[derive(Default)]
pub(super) struct PathPages(ipp_render_scene::path_cache::PathPage<Rc<Object>>);

impl ipp_render_scene::path_cache::PathPages for PathPages {
    type Device = Device;
    type GlyphPages = GlyphPages;
    type Buffer = Rc<Object>;

    fn same_buffer(a: &Rc<Object>, b: &Rc<Object>) -> bool {
        Rc::ptr_eq(a, b)
    }

    fn rasterize(device: &Device, passes: &[GlyphPass<'_, Self>]) -> Result<(), &'static str> {
        device.rasterize_glyphs(passes)
    }

    fn upload(&mut self, device: &Device, data: &[[f32; 4]]) -> Option<(Rc<Object>, u32)> {
        self.0.append(
            data.len(),
            usize::MAX,
            |capacity| device.path_page(capacity).map(Rc::new),
            |page, start| device.write_path(page, start, data).then(|| page.clone()),
            || device.path(data).map(Rc::new),
        )
    }
}

#[derive(Default)]
pub(super) struct GlyphPages;

impl GlyphDevice for GlyphPages {
    type Context = Device;
    type GlyphAtlasPage = Rc<Object>;
    type Texture = Rc<Object>;
    type Error = ();

    fn create(&self, device: &Device) -> Result<Rc<Object>, ()> {
        device.glyph_page(ATLAS_PAGE_SIZE).map(Rc::new).ok_or(())
    }

    fn glyph_atlas_texture(page: &Rc<Object>) -> &Rc<Object> {
        page
    }

    fn error(_: &'static str) {}
}
