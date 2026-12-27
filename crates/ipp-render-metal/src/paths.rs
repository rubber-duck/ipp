use ipp_render_scene::glyph_atlas::{ATLAS_PAGE_SIZE, GlyphDevice};
use ipp_render_scene::glyph_images::GlyphPass;

use std::rc::Rc;

use crate::device::{Device, Object};

pub(super) type PathCache = ipp_render_scene::path_cache::PathCache<PathPages>;

const PATH_PAGE_RECORDS: usize = 64 * 1024;

/// Append to unused ranges only. Paths and submitted Metal commands retain
/// old pages independently of the current allocation cursor.
#[derive(Default)]
pub(super) struct PathPages {
    current: Option<Rc<Object>>,
    next_record: usize,
}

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
        if data.len() > PATH_PAGE_RECORDS {
            return Some((Rc::new(device.path(data)?), 0));
        }
        if self.current.is_none() || self.next_record + data.len() > PATH_PAGE_RECORDS {
            self.current = Some(Rc::new(device.path_page(PATH_PAGE_RECORDS)?));
            self.next_record = 0;
        }
        let page = self.current.as_ref()?;
        let start = self.next_record;
        if !device.write_path(page, start, data) {
            return None;
        }
        self.next_record += data.len();
        Some((page.clone(), start as u32))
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
