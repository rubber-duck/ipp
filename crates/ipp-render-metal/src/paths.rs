use std::rc::Rc;

use crate::device::{Device, Object};

pub(super) type Path = ipp_render_scene::path_cache::UploadedPath<Rc<Object>>;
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
    type Buffer = Rc<Object>;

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
