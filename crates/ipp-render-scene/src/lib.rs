//! Shared preparation from immutable render publications, independent of GPU APIs.

pub mod assets;
pub mod camera;
pub mod lighting;
pub mod material;
pub mod mesh;
pub mod transparency;
pub mod triangle_order;

pub mod analytic_surface;
pub mod canvas;
pub mod canvas_damage;
pub mod canvas_images;
pub mod canvas_primitives;
mod fill_grid;
pub mod glyph_atlas;
pub mod glyph_images;
pub mod particles;
pub mod path_cache;
pub mod path_masks;
pub mod paths;
pub mod readback;
pub mod screen_damage;
pub mod statistics;
pub mod surface_budget;
pub mod surface_cache;
