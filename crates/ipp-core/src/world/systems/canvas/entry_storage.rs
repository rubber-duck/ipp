//! Scratch storage for immutable Canvas leaf entries. A replaced entry is
//! usually still in the latest publication. By the next walk its readers
//! have often finished, so we can reuse its allocation for any changed leaf.

use super::{CanvasPaintEntry, CanvasPrimitive};
use std::sync::Arc;

// Bound the per-World cost of a burst of edits, including nested storage.
// Never retain a polygon, a path or a long glyph run just to reuse a slot.
const MAX_ENTRIES: usize = 128;
const MAX_GLYPH_BYTES: usize = 1024;

#[derive(Default)]
pub(super) struct CanvasEntryStorage {
    // The prefix before `used` was retired during this walk. Only the
    // remaining slots are candidates, each tried at most once.
    retired: Vec<Arc<CanvasPaintEntry>>,
    used: usize,
}

impl CanvasEntryStorage {
    pub fn replace(
        &mut self,
        previous: Option<Arc<CanvasPaintEntry>>,
        next: CanvasPaintEntry,
    ) -> Arc<CanvasPaintEntry> {
        if self.used < MAX_ENTRIES
            && let Some(previous) = previous
            && can_retain(&previous)
        {
            let at = self.used;
            self.used += 1;

            if let Some(slot) = self.retired.get_mut(at) {
                let mut candidate = std::mem::replace(slot, previous);
                // A renderer, historical publication or even a weak observer
                // can still refer to the entry. Never write through an alias.
                if let Some(entry) = Arc::get_mut(&mut candidate) {
                    *entry = next;
                    return candidate;
                }
            } else {
                self.retired.push(previous);
            }
        }

        Arc::new(next)
    }

    pub fn finish_walk(&mut self) {
        self.retired.truncate(self.used);
        self.used = 0;
    }

    pub fn clear(&mut self) {
        self.retired.clear();
        self.used = 0;
    }
}

fn can_retain(entry: &CanvasPaintEntry) -> bool {
    let CanvasPaintEntry::Primitive {
        space: None,
        primitive,
        ..
    } = entry
    else {
        return false;
    };

    match primitive {
        CanvasPrimitive::Glyphs {
            glyphs,
            ..
        } => std::mem::size_of_val(glyphs.as_ref()) <= MAX_GLYPH_BYTES,
        CanvasPrimitive::Box {
            ..
        }
        | CanvasPrimitive::Bitmap {
            ..
        }
        | CanvasPrimitive::Drawing {
            ..
        } => true,
        CanvasPrimitive::Html {
            ..
        }
        | CanvasPrimitive::Path {
            ..
        } => false,
    }
}

#[cfg(test)]
#[path = "entry_storage_tests.rs"]
mod tests;
