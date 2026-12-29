//! Apple system WebKit producer. A request owns its view and mutable staging
//! target until cancellation. Only converted private textures reach Canvas.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ffi::{CString, c_char, c_void},
    path::{Path, PathBuf},
    ptr::NonNull,
    time::{Duration, Instant},
};

use ipp_core::{
    HostRuntime,
    services::web_content::{WebContentRequestId, WebContentSourceId, WebContentStatus},
};
use ipp_render_metal::{MetalRenderService, MetalWebLayer};

#[cfg(target_os = "macos")]
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "ipp_webkit", kind = "static")]
#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {
    #[cfg(target_os = "macos")]
    fn ipp_webkit_pump();

    fn ipp_webkit_open(
        file: *const c_char,
        root: *const c_char,
        parent: *mut c_void,
        texture: *mut c_void,
        queue: *mut c_void,
        mode: u8,
        video_script: *const c_char,
    ) -> *mut c_void;

    fn ipp_webkit_render(handle: *mut c_void) -> i32;

    fn ipp_webkit_close(handle: *mut c_void);
}

// Leave room in the 32-image Metal pool for a replacement alongside the
// staging and published images of every active page.
const MAX_PAGES: usize = 15;

pub(super) struct Setup {
    pub(super) root: PathBuf,
    pub(super) pages: Vec<(String, PathBuf)>,
    pub(super) parent: *mut c_void,
    #[cfg(target_os = "macos")]
    pub(super) capture_interval: Duration,
    #[cfg(target_os = "macos")]
    pub(super) input: bool,
    #[cfg(target_os = "macos")]
    pub(super) https: bool,
}

thread_local! {
    static SETUP: RefCell<Option<Setup>> = const { RefCell::new(None) };
}

pub(super) fn configure(setup: Setup) {
    SETUP.set(Some(setup));
}

// Shared with IPPWebPageMode in webkit.m. Named pages are always display-only.
#[repr(u8)]
#[derive(Clone, Copy)]
pub(super) enum PageMode {
    Display = 0,
    #[cfg(target_os = "macos")]
    Local = 1,
    #[cfg(target_os = "macos")]
    LocalWithHttps = 2,
    #[cfg(target_os = "macos")]
    Https = 3,
}

pub(super) struct Page {
    pub(super) handle: NonNull<c_void>,
    layer: MetalWebLayer,
    bytes: usize,
}

impl Page {
    fn open(
        root: &CString,
        parent: *mut c_void,
        renderer: &MetalRenderService,
        file: &CString,
        size: [u32; 2],
        bytes: usize,
        mode: PageMode,
    ) -> Result<Self, String> {
        let layer = renderer.web_layer(size, bytes)?;
        let (texture, queue) = layer.native_objects();

        #[cfg(target_os = "macos")]
        let video_script = concat!(include_str!("webkit_video.js"), "\0")
            .as_ptr()
            .cast();
        #[cfg(target_os = "ios")]
        let video_script = std::ptr::null();

        // SAFETY: Paths live through the synchronous call. The macOS script is
        // static and NUL-terminated. UIKit ignores it. The native page retains
        // both Metal objects. UIKit lends its container for the entire Host run
        // and AppKit ignores the null parent. Only the main thread accesses views.
        let handle = unsafe {
            ipp_webkit_open(
                file.as_ptr(),
                root.as_ptr(),
                parent,
                texture,
                queue,
                mode as u8,
                video_script,
            )
        };
        Ok(Self {
            handle: NonNull::new(handle).ok_or("could not attach WebKit layer")?,
            layer,
            bytes,
        })
    }

    fn render(
        &self,
        renderer: &MetalRenderService,
    ) -> Result<Option<ipp_render_metal::MetalWebImage>, String> {
        // SAFETY: The page is retained across this synchronous call.
        // All writes precede conversion on the layer's Metal queue.
        match unsafe { ipp_webkit_render(self.handle.as_ptr()) } {
            0 => Ok(None),
            1 => renderer.import_web_layer(&self.layer).map(Some),
            _ => Err("page load or layer rendering failed".into()),
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: Each successful open transfers one retain. Closing synchronously
        // detaches the view on the UI thread before the Metal layer drops.
        unsafe { ipp_webkit_close(self.handle.as_ptr()) };
    }
}

pub(super) struct WebKitProvider {
    root: CString,
    #[cfg(target_os = "macos")]
    input: Option<crate::webkit_input::WebKitInput>,
    parent: *mut c_void,
    sources: BTreeMap<WebContentSourceId, CString>,
    pages: BTreeMap<WebContentRequestId, Page>,
    capture_interval: Duration,
    next_capture: Instant,
    requests: Vec<WebContentRequestId>,
}

fn path_string(path: &Path) -> Result<CString, String> {
    CString::new(path.to_str().ok_or("WebKit requires UTF-8 paths")?)
        .map_err(|error| error.to_string())
}

pub(super) fn local_page(root: &Path, relative: &Path) -> Result<CString, String> {
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if relative.is_absolute()
        || !path.starts_with(root)
        || !path.is_file()
        || path.extension().is_none_or(|extension| extension != "html")
    {
        return Err("WebKit page must be an HTML file within the configured directory".into());
    }
    path_string(&path)
}

// AppKit runs on the Host thread. Preserve the capture phase across wakeup
// jitter so a slightly late tick doesn't cost an extra Host frame. Drop
// missed intervals after stalls. UIKit keeps its existing minimum spacing.
fn capture_deadline(deadline: Instant, now: Instant, interval: Duration) -> Instant {
    let next = deadline + interval;
    if cfg!(target_os = "macos") && next > now {
        next
    } else {
        now + interval
    }
}

impl WebKitProvider {
    pub(super) fn initialize(host: &mut HostRuntime) -> Result<Option<Self>, String> {
        let Some(setup) = SETUP.take() else {
            return Ok(None);
        };
        let root = setup
            .root
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let mut names = BTreeSet::new();
        let mut sources = BTreeMap::new();
        for (name, relative) in &setup.pages {
            #[cfg(target_os = "macos")]
            if setup.input && name.starts_with("webkit:input:") {
                return Err("Reserved WebKit input source prefix".into());
            }
            if name.is_empty() || !names.insert(name) {
                return Err("WebKit page source names must be nonempty and unique".into());
            }
            let file = local_page(&root, relative)?;
            sources.insert(host.web_content_mut().register_source(name.as_str()), file);
        }

        Ok(Some(Self {
            root: path_string(&root)?,
            #[cfg(target_os = "macos")]
            input: setup
                .input
                .then(|| crate::webkit_input::WebKitInput::new(root, setup.https)),
            parent: setup.parent,
            sources,
            pages: BTreeMap::new(),
            #[cfg(target_os = "macos")]
            capture_interval: setup.capture_interval,
            #[cfg(target_os = "ios")]
            capture_interval: Duration::from_secs(1) / 30,
            next_capture: Instant::now(),
            requests: Vec::new(),
        }))
    }

    #[cfg(target_os = "macos")]
    pub(super) fn command(
        &mut self,
        host: &mut HostRuntime,
        command: ipp_server::presentation::native_html::NativeHtmlCommand<'_>,
    ) -> Result<Vec<u8>, String> {
        self.input
            .as_mut()
            .ok_or("WebKit input requires --webkit-input")?
            .command(host, &mut self.sources, &self.pages, command)
    }

    pub(super) fn tick(&mut self, host: &mut HostRuntime, renderer: &mut MetalRenderService) {
        self.pages
            .retain(|id, _| host.web_content().request(*id).is_some());
        #[cfg(target_os = "macos")]
        if !self.pages.is_empty() || host.web_content().requests().next().is_some() {
            // SAFETY: The macOS executable drives AppKit on its main thread.
            // Delegates update only the private native page, never the Host.
            unsafe { ipp_webkit_pump() };
        }

        let now = Instant::now();
        if now < self.next_capture {
            return;
        }

        self.next_capture = capture_deadline(self.next_capture, now, self.capture_interval);

        renderer.prune_web_images(host);
        let mut staging = self.pages.values().map(|page| page.bytes).sum::<usize>();
        self.requests.clear();
        self.requests.extend(
            host.web_content()
                .requests()
                .filter(|request| {
                    self.sources.contains_key(&request.source)
                        && host.web_content().status(request.target)
                            != WebContentStatus::Unavailable
                })
                .map(|request| request.id),
        );
        for &id in &self.requests {
            let Some(request) = host.web_content().request(id) else {
                continue;
            };
            let source = request.source;
            let Some(file) = self.sources.get(&source) else {
                continue;
            };
            let size = request.logical_size.map(|axis| axis.ceil() as u32);
            let fresh = !self.pages.contains_key(&id);
            if size.contains(&0)
                || size
                    .iter()
                    .any(|&axis| axis > MetalRenderService::MAX_VIEWPORT)
                || (fresh && self.pages.len() >= MAX_PAGES)
            {
                let _ = host.web_content_mut().unavailable(id);
                continue;
            }

            // Reserve staging and the next immutable copy together. Pending loads
            // keep their layer, but never hold an image reservation between ticks.
            let bytes = (size[0] as usize * 4).next_multiple_of(256)
                * (size[1] as usize).next_multiple_of(64)
                + 16384;
            let reserved = if fresh {
                staging + bytes
            } else {
                staging
            };
            let Ok(image) = renderer.reserve_web_image(
                host,
                id,
                size,
                reserved,
                self.pages.len() + usize::from(fresh),
            ) else {
                if fresh {
                    let _ = host.web_content_mut().unavailable(id);
                }
                continue;
            };

            let result = (|| {
                let page = match self.pages.entry(id) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        #[cfg(target_os = "macos")]
                        let mode = self
                            .input
                            .as_ref()
                            .map_or(PageMode::Display, |adapter| adapter.mode(source));
                        #[cfg(target_os = "ios")]
                        let mode = PageMode::Display;
                        let page =
                            Page::open(&self.root, self.parent, renderer, file, size, bytes, mode)?;
                        staging = reserved;
                        entry.insert(page)
                    }
                };
                let Some(converted) = page.render(renderer)? else {
                    return Ok(false);
                };
                renderer.complete_web_image(host, id, image, converted)?;
                Ok::<_, String>(true)
            })();
            if !matches!(result, Ok(true)) {
                host.web_content_mut().discard_image(image);
            }
            if let Err(error) = result {
                if let Some(page) = self.pages.remove(&id) {
                    staging -= page.bytes;
                }
                let _ = host.web_content_mut().unavailable(id);
                ipp_core::diagnostic!(Warn, "[IPP Metal] webkit.unavailable error={error}");
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn late_wakeups_preserve_phase_without_accumulating_a_backlog() {
        let start = Instant::now();
        for fps in [30, 60] {
            let interval = Duration::from_secs(1) / fps;
            let late = start + Duration::from_millis(2);
            assert_eq!(capture_deadline(start, late, interval), start + interval);

            let stalled = start + interval * 3;
            assert_eq!(
                capture_deadline(start, stalled, interval),
                stalled + interval
            );
        }
    }
}
