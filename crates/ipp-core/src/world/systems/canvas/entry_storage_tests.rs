use super::*;
use crate::services::asset_management::AssetKey;
use crate::systems::canvas::{
    CanvasAffine, CanvasGlyph, CanvasPart, CanvasPrimitiveId, CanvasPrimitiveStyle, CanvasSpace,
    CanvasTarget,
};
use crate::{ComponentValue, EntityId};

fn label(revision: u64, count: usize) -> CanvasPaintEntry {
    let glyph = CanvasGlyph {
        glyph_id: 1,
        position: [1.0, 2.0],
        color: None,
    };
    let style = CanvasPrimitiveStyle {
        identity: CanvasPrimitiveId {
            target: CanvasTarget {
                entity: EntityId::from_bits(revision),
                component: ComponentValue::CANVAS_TEXT,
                incarnation: 1,
            },
            part: CanvasPart::Content,
        },
        position: [0.0; 2],
        scale: [1.0; 2],
        color: [1.0; 4],
        opacity: 1.0,
        clip: [0.0, 0.0, 100.0, 100.0],
        layer: 0,
    };
    CanvasPaintEntry::Primitive {
        geometry_revision: revision,
        material_revision: revision,
        space: None,
        primitive: CanvasPrimitive::Glyphs {
            style,
            glyphs: vec![glyph; count].into(),
            font: AssetKey {
                slot: 1,
                generation: 1,
            },
            font_size: 12.0,
        },
    }
}

#[test]
fn reuse_requires_exclusive_ownership_and_replaces_the_whole_entry() {
    let mut storage = CanvasEntryStorage::default();
    let first = Arc::new(label(1, 1));
    let address = Arc::as_ptr(&first);
    let second = storage.replace(Some(first), label(2, 2));
    let reader = second.clone();
    storage.finish_walk();

    let third = storage.replace(Some(second), label(3, 3));
    assert_eq!(Arc::as_ptr(&third), address);
    assert_eq!(*third, label(3, 3));
    let observer = Arc::downgrade(&third);
    storage.finish_walk();

    let fourth = storage.replace(Some(third), label(4, 4));
    assert!(!Arc::ptr_eq(&reader, &fourth));
    assert_eq!(*reader, label(2, 2));
    storage.finish_walk();

    let fifth = storage.replace(Some(fourth), label(5, 5));
    assert!(observer.upgrade().is_none());
    assert_eq!(*fifth, label(5, 5));
}

#[test]
fn a_large_walk_cannot_pin_unbounded_entries_or_nested_storage() {
    let mut storage = CanvasEntryStorage::default();
    let short = label(1, 1);
    let long = label(2, MAX_GLYPH_BYTES / std::mem::size_of::<CanvasGlyph>() + 1);
    let mut rotated = short.clone();
    let CanvasPaintEntry::Primitive {
        space,
        ..
    } = &mut rotated
    else {
        unreachable!()
    };
    *space = Some(Arc::new(CanvasSpace {
        affine: CanvasAffine::IDENTITY,
        inverse: CanvasAffine::IDENTITY,
        polygon: vec![[0.0; 2]; 4],
    }));
    for entry in [long, rotated] {
        storage.replace(Some(Arc::new(entry)), short.clone());
    }
    assert!(storage.retired.is_empty());

    for _ in 0..MAX_ENTRIES * 2 {
        storage.replace(Some(Arc::new(short.clone())), short.clone());
    }
    storage.finish_walk();
    assert_eq!(storage.retired.len(), MAX_ENTRIES);

    storage.replace(Some(Arc::new(short.clone())), short);
    storage.finish_walk();
    assert_eq!(storage.retired.len(), 1);
    storage.clear();
    assert!(storage.retired.is_empty());
}
