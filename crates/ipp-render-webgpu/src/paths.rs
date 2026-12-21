use crate::{canvas_device::RecordBuffer, device::Graphics as Device};

pub(super) type Path = ipp_render_scene::path_cache::UploadedPath<wgpu::BindGroup>;
pub(super) type PathCache = ipp_render_scene::path_cache::PathCache<PathPages>;

const PATH_PAGE_RECORDS: usize = 64 * 1024;

/// Append to unused ranges only. Paths and submitted WebGPU commands retain
/// old pages independently of the current allocation cursor.
#[derive(Default)]
pub(super) struct PathPages {
    current: Option<RecordBuffer>,
    next_record: usize,
}

impl ipp_render_scene::path_cache::PathPages for PathPages {
    type Device = Device;
    type Buffer = wgpu::BindGroup;

    fn upload(&mut self, device: &Device, data: &[[f32; 4]]) -> Option<(wgpu::BindGroup, u32)> {
        let limit = RecordBuffer::limit(&device.device);
        if data.len() > limit {
            return None;
        }
        let page_size = PATH_PAGE_RECORDS.min(limit);
        if data.len() > page_size {
            let table = RecordBuffer::new(device, 2, data.len());
            table.write(&device.queue, 0, data);
            return Some((table.bind, 0));
        }
        if self.current.is_none() || self.next_record + data.len() > page_size {
            self.current = Some(RecordBuffer::new(device, 2, page_size));
            self.next_record = 0;
        }
        let page = self.current.as_ref()?;
        let start = self.next_record;
        page.write(&device.queue, start, data);
        self.next_record += data.len();
        Some((page.bind.clone(), start as u32))
    }
}
