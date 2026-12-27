//! Shared allocation-free ABI for stateless immutable resource generators.
//!
//! Hosts own source identity, input loading, output retention and library lifetime.
//! A provider borrows input for one synchronous call and emits complete named byte
//! payloads. The Host copies every callback payload before returning. Only a final
//! success status commits the complete family; any failure discards every output.

use std::ffi::c_void;

/// Exact native symbol name, including the terminator required by native loaders.
pub const ENTRY_SYMBOL: &[u8] = b"ipp_resource_provider_v1\0";
/// Current ABI version. Incompatible layouts require a new version and symbol.
pub const ABI_VERSION: u32 = 1;
/// The complete named output family was emitted successfully.
pub const STATUS_OK: u32 = 0;
/// Request or immutable input was malformed.
pub const STATUS_INVALID_INPUT: u32 = 1;
/// Valid inputs could not produce a valid resource family.
pub const STATUS_GENERATION_FAILED: u32 = 2;
/// The Host callback rejected an output or cancelled the call.
pub const STATUS_OUTPUT_REJECTED: u32 = 3;
/// Provider code panicked; no emitted payload may be committed.
pub const STATUS_PANICKED: u32 = 4;

/// Copy one complete named resource into Host-owned storage.
///
/// Names are nonempty UTF-8 relative paths with no empty, `.` or `..` segment.
/// An empty name is reserved for UTF-8 failure detail and never names an output.
/// Zero means accepted; any other result asks the provider to stop emitting.
/// The provider invokes callbacks serially on the thread calling `generate`.
/// The callback must not unwind, retain borrowed pointers, trigger overlapping
/// callbacks or reenter the provider. The Host may exclusively borrow its context
/// for each callback because neither concurrency nor reentrancy is permitted.
pub type ResourceOutputCallback = unsafe extern "C" fn(
    context: *mut c_void,
    name: *const u8,
    name_len: usize,
    bytes: *const u8,
    bytes_len: usize,
) -> u32;

/// Generate one family synchronously, without retaining any pointer after return.
///
/// The caller guarantees readable immutable input/request ranges and a valid
/// callback/context for the duration of the call. Null pointers are permitted
/// only with zero length. A provider may invoke the callback multiple times.
/// The Host serializes calls against one loaded implementation and keeps the
/// library loaded until the call and all callbacks have completed.
pub type GenerateResourcesFn = unsafe extern "C" fn(
    request: *const u8,
    request_len: usize,
    input: *const u8,
    input_len: usize,
    output: ResourceOutputCallback,
    context: *mut c_void,
) -> u32;

/// Stable version-one function table. No Rust allocation or trait object crosses it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ResourceProviderV1 {
    /// Must equal [`ABI_VERSION`].
    pub abi_version: u32,
    /// Must equal the Host's `size_of::<ResourceProviderV1>()` for version one.
    pub struct_size: u32,
    /// Stateless synchronous generation implementation; Hosts reject a null entry.
    pub generate: Option<GenerateResourcesFn>,
}

/// Exported entry function type. Its table remains valid while the library is loaded.
pub type ResourceProviderEntry = unsafe extern "C" fn() -> *const ResourceProviderV1;
