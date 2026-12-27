//! Retained Canvas images and their exact inclusion evidence.
use crate::device::Target;
use ipp_core::{OutputRef, WorldPublicationId};
use ipp_render_scene::canvas_images::CanvasContent;
use std::collections::BTreeMap;

pub(super) struct CachedCanvas {
    pub target: Target,
    pub content: Option<CanvasContent>,
    pub included: BTreeMap<OutputRef, WorldPublicationId>,
    pub time: f64,
    pub frame: u64,
    pub band: u8,
}
