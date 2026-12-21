//! Native Metal Host entry point for UIKit applications.

#[cfg(target_os = "ios")]
mod host_services;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(all(target_os = "ios", feature = "instrumentation"))]
#[global_allocator]
static ALLOCATOR: ipp_core::profiling::CountingAllocator = ipp_core::profiling::CountingAllocator;
#[cfg(all(target_os = "ios", feature = "instrumentation"))]
mod profiling;
