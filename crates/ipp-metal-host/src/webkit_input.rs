//! macOS adapter for the exclusive native HTML presentation connection.
//! Only client registrations can receive input. Named render-only sources
//! and new incarnations after a disconnect are outside that authority.
use std::{
    collections::BTreeMap,
    ffi::{CString, c_char, c_void},
    path::{Path, PathBuf},
};

use ipp_core::{
    HostRuntime,
    services::web_content::{
        WebContentRequest, WebContentRequestId, WebContentSourceId, WebContentStatus,
    },
};
use ipp_server::presentation::native_html::{NativeHtmlCommand, NativeHtmlInput, append_event};

use crate::webkit::{Page, PageMode, local_page};

unsafe extern "C" {
    fn ipp_webkit_valid_https(address: *const c_char) -> bool;
    fn ipp_webkit_pointer(page: *mut c_void, kind: u8, button: u32, values: *const f64);
    fn ipp_webkit_key(page: *mut c_void, code: u32, modifiers: u32);
    fn ipp_webkit_text(page: *mut c_void, text: *const u8, length: usize);
    fn ipp_webkit_blur(page: *mut c_void);
    fn ipp_webkit_link(page: *mut c_void, buffer: *mut c_char, capacity: usize) -> usize;
}

struct Registration {
    source: WebContentSourceId,
    mode: PageMode,
    reported_failure: Option<WebContentRequestId>,
}

pub(super) struct WebKitInput {
    root: PathBuf,
    https: bool,
    registrations: BTreeMap<u32, Registration>,
    next: u64,
}

impl WebKitInput {
    pub(super) fn new(root: PathBuf, https: bool) -> Self {
        Self {
            root,
            https,
            registrations: BTreeMap::new(),
            next: 0,
        }
    }

    pub(super) fn mode(&self, source: WebContentSourceId) -> PageMode {
        self.registrations
            .values()
            .find(|registration| registration.source == source)
            .map_or(PageMode::Display, |registration| registration.mode)
    }

    fn destination(&self, page: &str) -> Result<(CString, PageMode), String> {
        if page.starts_with("https://") {
            if !self.https {
                return Err("HTTPS pages require --webkit-https".into());
            }

            let url = CString::new(page).map_err(|error| error.to_string())?;
            // SAFETY: The NUL-terminated input is only borrowed synchronously.
            // Foundation parses it with the same URL rules used to open the view.
            if !unsafe { ipp_webkit_valid_https(url.as_ptr()) } {
                return Err("Invalid HTTPS address".into());
            }

            return Ok((url, PageMode::Https));
        }

        if page.contains(':') {
            return Err("Expected a bundled HTML page or an HTTPS URL".into());
        }

        let file = local_page(&self.root, Path::new(page))?;
        let mode = if self.https {
            PageMode::LocalWithHttps
        } else {
            PageMode::Local
        };

        Ok((file, mode))
    }

    pub(super) fn command(
        &mut self,
        host: &mut HostRuntime,
        sources: &mut BTreeMap<WebContentSourceId, CString>,
        pages: &BTreeMap<WebContentRequestId, Page>,
        command: NativeHtmlCommand<'_>,
    ) -> Result<Vec<u8>, String> {
        let mut reply = Vec::new();
        match command {
            NativeHtmlCommand::Register {
                id,
                page,
            } => {
                if self.registrations.contains_key(&id) || self.registrations.len() >= 32 {
                    return Err("WebKit source capacity or identity conflict".into());
                }

                let (destination, mode) = self.destination(page)?;
                self.next = self
                    .next
                    .checked_add(1)
                    .ok_or("WebKit source identity exhausted")?;
                let name = format!("webkit:input:{}", self.next);
                let source = host.web_content_mut().register_source(name.as_str());

                self.registrations.insert(
                    id,
                    Registration {
                        source,
                        mode,
                        reported_failure: None,
                    },
                );
                sources.insert(source, destination);
                reply = name.into_bytes();
            }
            NativeHtmlCommand::Release(id) => {
                if let Some(Registration {
                    source,
                    ..
                }) = self.registrations.remove(&id)
                {
                    host.web_content_mut().revoke_source(source);
                    sources.remove(&source);
                }
            }
            NativeHtmlCommand::Disconnect => {
                for Registration {
                    source,
                    ..
                } in std::mem::take(&mut self.registrations).into_values()
                {
                    host.web_content_mut().revoke_source(source);
                    sources.remove(&source);
                }
            }
            NativeHtmlCommand::Input {
                id,
                event,
            } => {
                if let Some(registration) = self.registrations.get(&id)
                    && let Some(request) = single_request(host, registration.source)
                    && let Some(page) = pages.get(&request.id)
                {
                    dispatch(page, event);
                }
            }
            NativeHtmlCommand::Poll => {
                for (&id, registration) in &mut self.registrations {
                    let Some(request) = single_request(host, registration.source) else {
                        continue;
                    };

                    if host.web_content().status(request.target) == WebContentStatus::Unavailable {
                        if registration.reported_failure != Some(request.id) {
                            registration.reported_failure = Some(request.id);
                            append_event(&mut reply, id, 2, "WebKit page unavailable");
                        }
                        continue;
                    }

                    if let Some(page) = pages.get(&request.id) {
                        let mut url = [0u8; 4096];

                        // SAFETY: The live page and exclusive output buffer are borrowed
                        // synchronously on the main thread. The adapter retains neither.
                        let length = unsafe {
                            ipp_webkit_link(
                                page.handle.as_ptr(),
                                url.as_mut_ptr().cast(),
                                url.len(),
                            )
                        };
                        if length > 0 {
                            let link =
                                std::str::from_utf8(&url[..length]).map_err(|e| e.to_string())?;
                            append_event(&mut reply, id, 3, link);
                        }
                    }
                }
            }
        }

        Ok(reply)
    }
}

// A client registration names one consumer. Look up live requests rather
// than cached pages, which may be waiting for the next retirement pass.
fn single_request(host: &HostRuntime, source: WebContentSourceId) -> Option<&WebContentRequest> {
    let mut requests = host
        .web_content()
        .requests()
        .filter(|request| request.source == source);
    let request = requests.next()?;

    requests.next().is_none().then_some(request)
}

fn dispatch(page: &Page, event: NativeHtmlInput<'_>) {
    let handle = page.handle.as_ptr();

    // SAFETY: Page owns this retained Objective-C object until drop. All
    // calls run synchronously on the macOS Host main thread, copy borrowed
    // data before returning and never reenter or retain the Rust runtime.
    unsafe {
        match event {
            NativeHtmlInput::Pointer {
                kind,
                button,
                values,
            } => ipp_webkit_pointer(handle, kind, button, values.as_ptr()),
            NativeHtmlInput::Key {
                code,
                modifiers,
            } => ipp_webkit_key(handle, code, modifiers),
            NativeHtmlInput::Text(text) => ipp_webkit_text(handle, text.as_ptr(), text.len()),
            NativeHtmlInput::Blur => ipp_webkit_blur(handle),
        }
    }
}

#[test]
fn https_requires_host_authorization_and_an_uncredentialed_absolute_url() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local = WebKitInput::new(root.clone(), false);
    let remote = WebKitInput::new(root, true);
    let address = "https://example.org:8443/path?q=1#fragment";
    assert!(local.destination(address).is_err());
    let (url, mode) = remote.destination(address).unwrap();
    assert!(matches!(mode, PageMode::Https));
    assert_eq!(url.to_bytes(), address.as_bytes());

    for invalid in [
        "https:///path",
        "https://user:pass@example.org",
        "https://example.org/\0bad",
        "http://example.org/",
        "file:///etc/hosts",
        "javascript:alert(1)",
        "data:text/html,test",
        "../other.html",
    ] {
        assert!(remote.destination(invalid).is_err(), "{invalid}");
    }
}
