use super::GuiEntityLayoutWork;
use crate::systems::canvas::{CanvasPaintEntry, CanvasPrimitive, CanvasPublication, CanvasText};
use crate::systems::gui::layout::GuiLayout;
use crate::systems::gui::local::test_support::GuiRoutedHost;
use crate::{Command, ComponentValue, EntityId, EntityRef, FieldValue, FieldWrite};

fn text(host: &mut GuiRoutedHost, layout: GuiLayout) -> EntityId {
    host.create(vec![
        ComponentValue::GuiLayout(layout),
        ComponentValue::CanvasText(CanvasText {
            sensitive: false,
            text: "a".into(),
            source: "gui-font:///body.ippf".into(),
            variant: 0,
            font_size: 10.0,
        }),
        ComponentValue::CanvasStyle(Default::default()),
    ])
}

fn edit(entity: EntityId, text: &str) -> Command {
    Command::SetField {
        entity: EntityRef::Handle(entity),
        component: ComponentValue::CANVAS_TEXT,
        field: FieldWrite {
            offset: std::mem::offset_of!(CanvasText, text) as u32,
            value: FieldValue::String(text.into()),
        },
    }
}

fn glyph_ids(canvas: &CanvasPublication, entity: EntityId) -> Vec<u32> {
    canvas
        .entries
        .iter()
        .find_map(|entry| match entry.as_ref() {
            CanvasPaintEntry::Primitive {
                primitive:
                    CanvasPrimitive::Glyphs {
                        style,
                        glyphs,
                        ..
                    },
                ..
            } if style.identity.target.entity == entity => {
                Some(glyphs.iter().map(|glyph| glyph.glyph_id).collect())
            }
            _ => None,
        })
        .unwrap()
}

#[test]
fn fixed_and_equal_intrinsic_text_patch_only_the_edited_runs() {
    let mut host = GuiRoutedHost::new();
    let fixed = text(
        &mut host,
        GuiLayout {
            width: 86.0,
            height: 18.0,
            ..Default::default()
        },
    );
    let intrinsic = text(&mut host, GuiLayout::default());
    let sibling = text(&mut host, GuiLayout::default());
    let before = host.canvas();

    // The font fixture gives a and e identical advances and distinct glyphs.
    host.apply(vec![edit(fixed, "AAA"), edit(intrinsic, "e")]);
    let after = host.canvas();
    assert_eq!(glyph_ids(&before, fixed), [3]);
    assert_eq!(glyph_ids(&after, fixed), [1, 1, 1]);
    assert_eq!(glyph_ids(&after, intrinsic), [5]);
    assert_eq!(glyph_ids(&after, sibling), [3]);
    assert!(after.paint_revision > before.paint_revision);
    assert_eq!(after.input_revision, before.input_revision);

    let world = host.gui.world_mut(host.world.id()).unwrap();
    let work = world.gui_entity_layout_statistics().unwrap().latest;
    assert_eq!(
        work,
        GuiEntityLayoutWork {
            text_measurements: 2,
            ..Default::default()
        }
    );
    let canvas = world.canvas_work().unwrap();
    assert!(canvas.patched);
    assert_eq!((canvas.entities, canvas.replaced), (2, 2));
    assert_eq!(world.gui_entity_layout(fixed).unwrap().size, [86.0, 18.0]);
}

#[test]
fn intrinsic_growth_reflows_and_preserves_a_fixed_edit_in_the_same_batch() {
    let mut host = GuiRoutedHost::new();
    let fixed = text(
        &mut host,
        GuiLayout {
            width: 86.0,
            height: 18.0,
            ..Default::default()
        },
    );
    let intrinsic = text(&mut host, GuiLayout::default());
    let sibling = text(&mut host, GuiLayout::default());
    let before = host
        .gui
        .world_mut(host.world.id())
        .unwrap()
        .gui_entity_layout(sibling)
        .unwrap();

    host.apply(vec![edit(fixed, "VV"), edit(intrinsic, "a\na")]);
    assert_eq!(glyph_ids(&host.canvas(), fixed), [2, 2]);
    let world = host.gui.world_mut(host.world.id()).unwrap();
    let work = world.gui_entity_layout_statistics().unwrap().latest;
    assert_eq!((work.reflows, work.text_measurements), (1, 2));
    assert!(world.canvas_work().unwrap().full);
    assert!(world.gui_entity_layout(sibling).unwrap().origin[1] > before.origin[1]);
}

#[test]
fn simultaneous_width_edit_remeasures_with_the_new_wrapping_constraint() {
    let mut host = GuiRoutedHost::new();
    let entity = text(
        &mut host,
        GuiLayout {
            width: 86.0,
            ..Default::default()
        },
    );
    let before = host
        .gui
        .world_mut(host.world.id())
        .unwrap()
        .gui_entity_layout(entity)
        .unwrap();

    host.apply(vec![
        edit(entity, "a a a"),
        Command::SetField {
            entity: EntityRef::Handle(entity),
            component: ComponentValue::GUI_LAYOUT,
            field: FieldWrite {
                offset: std::mem::offset_of!(GuiLayout, width) as u32,
                value: FieldValue::F32(10.0),
            },
        },
    ]);
    let world = host.gui.world_mut(host.world.id()).unwrap();
    let after = world.gui_entity_layout(entity).unwrap();
    assert_eq!(after.size[0], 10.0);
    assert!(after.size[1] > before.size[1]);
    assert_eq!(
        world.gui_entity_layout_statistics().unwrap().latest.reflows,
        1
    );
}
