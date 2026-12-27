//! Ordinary asynchronous I/O backed by a reloadable native generator.

use super::{
    library::{LoadedProvider, ResourceFamily, valid_output},
    manifest::{RevisionSnapshot, valid_revision},
};
use ipp_core::services::io::{
    BufferIoReader, IoListFuture, IoOpenReadFuture, IoReadOptions, IoReader, IoSource,
};
use ipp_host_session::services::task_scheduler::IoScheduler;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Host-authorized shared libraries with immutable revision-qualified resources.
/// Identifiers are `prefix + revision + '/' + request + '/' + output`.
/// A `-` request segment passes an empty request to the implementation.
#[derive(Clone)]
pub struct NativeResourceProvider {
    prefix: String,
    root: PathBuf,
    scheduler: IoScheduler,
    state: Arc<Mutex<ProviderState>>,
}

struct CachedFamily {
    resources: ResourceFamily,
    touched: u64,
    bytes: usize,
}

struct ProviderState {
    // Unload code before removing its backing snapshots (required on Windows).
    active: Option<(String, LoadedProvider)>,
    revisions: BTreeMap<String, RevisionSnapshot>,
    families: BTreeMap<(String, String), CachedFamily>,
    clock: u64,
    cache_bytes: usize,
    cache_budget: usize,
}

impl NativeResourceProvider {
    /// Enable trusted revision manifests rooted at `root`; no library is loaded.
    /// Each `<revision>.provider` contains library and input paths on two lines.
    /// Relative paths resolve against the root. Publishers use new revision names
    /// and atomically replace files only after a completed build.
    pub fn new(
        prefix: &str,
        root: impl AsRef<Path>,
        scheduler: IoScheduler,
    ) -> Result<Self, String> {
        if prefix.is_empty() || !prefix.ends_with('/') {
            return Err("Provider prefix must end with '/'".into());
        }
        let root = root
            .as_ref()
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if !root.is_dir() {
            return Err("Provider manifest root must be a directory".into());
        }
        Ok(Self {
            prefix: prefix.into(),
            root,
            scheduler,
            state: Arc::new(Mutex::new(ProviderState {
                active: None,
                revisions: BTreeMap::new(),
                families: BTreeMap::new(),
                clock: 0,
                cache_bytes: 0,
                cache_budget: 64 << 20,
            })),
        })
    }

    /// Set the soft generated-byte cache budget; required readers retain their
    /// own backing. Evicted families regenerate from the immutable revision.
    pub fn set_cache_budget(&self, bytes: usize) {
        let mut state = self.state.lock().expect("native provider state");
        state.cache_budget = bytes;
        state.evict();
    }

    fn read(&self, identifier: &str, options: IoReadOptions) -> Result<Box<dyn IoReader>, String> {
        let path = identifier
            .strip_prefix(&self.prefix)
            .ok_or("Provider prefix mismatch")?;
        let (revision, rest) = path.split_once('/').ok_or("Missing provider revision")?;
        let (request, output) = rest.split_once('/').ok_or("Missing provider output")?;
        if !valid_revision(revision)
            || request.is_empty()
            || !request.is_ascii()
            || !valid_output(output)
        {
            return Err("Invalid provider source identifier".into());
        }
        let request = if request == "-" {
            ""
        } else {
            request
        };
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Native provider state is unavailable")?;
        let key = (revision.to_owned(), request.to_owned());
        state.clock = state.clock.saturating_add(1);
        let clock = state.clock;
        if !state.families.contains_key(&key) {
            if !state.revisions.contains_key(revision) {
                if options.recovery {
                    return Err("Immutable provider revision is unavailable for recovery".into());
                }
                let snapshot = RevisionSnapshot::read(&self.root, revision)?;
                let library = LoadedProvider::open(&snapshot.library)?;
                state.active = Some((revision.to_owned(), library));
                state.revisions.insert(revision.to_owned(), snapshot);
            }
            if !state
                .active
                .as_ref()
                .is_some_and(|(name, _)| name == revision)
            {
                let library = LoadedProvider::open(&state.revisions[revision].library)?;
                state.active = Some((revision.to_owned(), library));
            }
            let resources = state
                .active
                .as_ref()
                .unwrap()
                .1
                .generate(request, &state.revisions[revision].input)?;
            let bytes = resources
                .values()
                .try_fold(0usize, |total, resource| total.checked_add(resource.len()))
                .ok_or("Provider cache size overflow")?;
            state.cache_bytes = state
                .cache_bytes
                .checked_add(bytes)
                .ok_or("Provider cache size overflow")?;
            state.families.insert(
                key.clone(),
                CachedFamily {
                    resources,
                    touched: clock,
                    bytes,
                },
            );
        }
        let family = state.families.get_mut(&key).unwrap();
        family.touched = clock;
        let result = family
            .resources
            .get(output)
            .cloned()
            .ok_or("Provider output is unavailable".to_owned());
        state.evict();
        let bytes = result?;
        if options.max_bytes.is_some_and(|limit| bytes.len() > limit) {
            return Err("Provider input byte budget exhausted".into());
        }
        let length = bytes.len();
        Ok(Box::new(BufferIoReader::from_backing(bytes, 0..length)?))
    }
}

impl ProviderState {
    fn evict(&mut self) {
        while self.cache_bytes > self.cache_budget {
            let Some(key) = self
                .families
                .iter()
                .min_by_key(|(_, family)| family.touched)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            let family = self.families.remove(&key).unwrap();
            self.cache_bytes -= family.bytes;
        }
    }
}

impl IoSource for NativeResourceProvider {
    fn list(&mut self, _identifier: &str) -> IoListFuture {
        Box::pin(std::future::ready(Err(
            "Native provider enumeration is unsupported".into(),
        )))
    }

    fn open_read(&mut self, identifier: &str, options: IoReadOptions) -> IoOpenReadFuture {
        let source = self.clone();
        let identifier = identifier.to_owned();
        let scheduler = self.scheduler.clone();
        Box::pin(async move {
            scheduler
                .blocking(move || source.read(&identifier, options))
                .await
                .map_err(|error| error.to_string())?
        })
    }
}
