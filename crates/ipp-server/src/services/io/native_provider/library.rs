//! Version validation and copying at the shared-library boundary.

use ipp_resource_provider::{
    ABI_VERSION, ENTRY_SYMBOL, ResourceProviderEntry, ResourceProviderV1, STATUS_OK,
};
use std::{collections::BTreeMap, ffi::c_void, path::Path, sync::Arc};

pub(super) type ResourceFamily = BTreeMap<String, Arc<Vec<u8>>>;

pub(super) struct LoadedProvider {
    // Function pointers are used only while this owner keeps the library mapped.
    table: ResourceProviderV1,
    _library: libloading::Library,
}

impl LoadedProvider {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        // SAFETY: paths come only from trusted Host configuration and immutable
        // private snapshots. Providers obey the documented versioned ABI. The
        // Library owner remains live through table inspection and every call.
        let library =
            unsafe { libloading::Library::new(path) }.map_err(|error| error.to_string())?;
        // SAFETY: the versioned symbol is required to have ResourceProviderEntry's
        // C signature. Its table remains readable for this library's lifetime.
        let entry = unsafe { library.get::<ResourceProviderEntry>(ENTRY_SYMBOL) }
            .map_err(|error| error.to_string())?;
        // SAFETY: the entry is called while its library is live. It has no input,
        // owns its table, and cannot retain any Host borrow.
        let table = unsafe { entry() };
        if table.is_null() {
            return Err("Resource provider returned a null ABI table".into());
        }
        // SAFETY: the ABI requires the initial two u32 header fields even when
        // incompatible. Read only that prefix before validating the full size.
        let (version, size) = unsafe { ((*table).abi_version, (*table).struct_size) };
        if version != ABI_VERSION || size as usize != std::mem::size_of::<ResourceProviderV1>() {
            return Err("Incompatible resource provider ABI".into());
        }
        // SAFETY: the checked ABI promises the complete readable table. Copying
        // retains no table pointer; the library owns the function's lifetime.
        let table = unsafe { *table };
        if table.generate.is_none() {
            return Err("Resource provider has no generate function".into());
        }
        Ok(Self {
            table,
            _library: library,
        })
    }

    pub(super) fn generate(&self, request: &str, input: &[u8]) -> Result<ResourceFamily, String> {
        let mut output = Output::default();
        // SAFETY: request/input are immutable live slices for the entire call.
        // The callback receives exclusive access to output only synchronously;
        // the ABI forbids retaining pointers or reentrant/concurrent callbacks.
        // self keeps the library loaded until every callback and call returns.
        let status = unsafe {
            (self.table.generate.expect("validated provider function"))(
                request.as_ptr(),
                request.len(),
                input.as_ptr(),
                input.len(),
                collect_output,
                (&mut output as *mut Output).cast(),
            )
        };
        if status != STATUS_OK || output.error.is_some() {
            return Err(output
                .error
                .unwrap_or_else(|| format!("Resource provider failed with status {status}")));
        }
        if output.resources.is_empty() {
            return Err("Resource provider returned no resources".into());
        }
        Ok(output.resources)
    }
}

#[derive(Default)]
struct Output {
    resources: ResourceFamily,
    error: Option<String>,
}

pub(super) fn valid_output(name: &str) -> bool {
    !name.is_empty()
        && name
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

unsafe extern "C" fn collect_output(
    context: *mut c_void,
    name: *const u8,
    name_len: usize,
    bytes: *const u8,
    bytes_len: usize,
) -> u32 {
    // SAFETY: generate passes the unique Output borrow, and the provider contract
    // invokes callbacks synchronously without concurrency or retained pointers.
    let output = unsafe { &mut *context.cast::<Output>() };
    if output.error.is_some() {
        return 1;
    }
    // Never allow a Rust panic to cross the C boundary, including validation.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if (name_len != 0 && name.is_null())
            || (bytes_len != 0 && bytes.is_null())
            || name_len > isize::MAX as usize
            || bytes_len > isize::MAX as usize
        {
            return Err("Resource provider returned an invalid byte range".to_owned());
        }
        // SAFETY: the trusted ABI promises readable immutable ranges until this
        // callback returns. Empty ranges avoid null slices. We copy before return.
        let name = if name_len == 0 {
            &[]
        } else {
            // SAFETY: checked nonnull range; the ABI keeps it immutable and live
            // until this callback returns, and no borrowed pointer is retained.
            unsafe { std::slice::from_raw_parts(name, name_len) }
        };
        // SAFETY: same synchronous provider-owned lifetime as the name above.
        let bytes = if bytes_len == 0 {
            &[]
        } else {
            // SAFETY: checked nonnull range with the same callback-only lifetime
            // and immutability guarantee; the Host copies it before return.
            unsafe { std::slice::from_raw_parts(bytes, bytes_len) }
        };
        let name =
            std::str::from_utf8(name).map_err(|_| "Resource name is not UTF-8".to_owned())?;
        if name.is_empty() {
            return Err(String::from_utf8_lossy(bytes).chars().take(2048).collect());
        }
        if !valid_output(name) || output.resources.contains_key(name) {
            return Err("Resource provider returned an invalid or duplicate name".into());
        }
        let mut copy = Vec::new();
        copy.try_reserve_exact(bytes.len())
            .map_err(|_| "Resource output allocation failed".to_owned())?;
        copy.extend_from_slice(bytes);
        output.resources.insert(name.to_owned(), Arc::new(copy));
        Ok(())
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(error)) => {
            output.error = Some(error);
            1
        }
        Err(_) => {
            output.error = Some("Resource output callback panicked".into());
            1
        }
    }
}
