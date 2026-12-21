//! Shared preparation from immutable render publications, independent of GPU APIs.

pub mod lighting;
pub mod mesh;

pub mod analytic_surface;
pub mod canvas;
pub mod canvas_damage;
mod fill_grid;
pub mod particles;
pub mod path_cache;
pub mod path_masks;
pub mod paths;
pub mod screen_damage;
