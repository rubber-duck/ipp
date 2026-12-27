//! Lazy, revision-qualified native resource generators behind ordinary byte I/O.

mod library;
mod manifest;
mod source;

pub use source::NativeResourceProvider;

#[cfg(test)]
mod source_tests;
