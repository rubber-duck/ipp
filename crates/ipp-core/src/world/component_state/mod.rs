//! Component access, ordered edits of batch-local candidates and lifetime changes.

pub(super) mod access;
pub(super) mod mutation;
pub(super) mod observations;
pub(super) mod staging;

#[cfg(test)]
mod staging_tests;
