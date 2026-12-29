use super::*;
use crate::canvas_device::CanvasPipeline;
use bytemuck::Zeroable;

fn batch(slot: u32) -> Draws {
    Draws {
        owner: Some(slot),
        vertices: vec![CanvasVertex {
            slot,
            ..CanvasVertex::zeroed()
        }],
        records: vec![[slot as f32; 4]],
        runs: vec![Run {
            start: 0,
            end: 1,
            pipeline: CanvasPipeline::Overlay,
            records: 0..1,
            gui: true,
            masked: false,
            program: None,
            image: None,
            path: None,
        }],
        failed: 1,
        mask_pixels: 256,
        ..Default::default()
    }
}

#[test]
fn reuse_keeps_storage_without_previous_pass_state() {
    let mut scratch = CanvasScratch::default();
    let draws = batch(7);
    let vertices = draws.vertices.as_ptr();
    let records = draws.records.as_ptr();
    let runs = draws.runs.as_ptr();
    scratch.recycle(draws);

    let next = scratch.take();
    assert_eq!(next.vertices.as_ptr(), vertices);
    assert_eq!(next.records.as_ptr(), records);
    assert_eq!(next.runs.as_ptr(), runs);
    assert!(next.vertices.is_empty());
    assert!(next.records.is_empty());
    assert!(next.runs.is_empty());
    assert_eq!(next.owner, None);
    assert_eq!(next.failed, 0);
    assert_eq!(next.mask_pixels, 0);
}

#[test]
fn nested_passes_can_grow_and_reuse_independently() {
    let mut scratch = CanvasScratch::default();
    let mut parent = batch(3);
    let mut child = scratch.take();
    child.vertices.resize(1024, CanvasVertex::zeroed());
    child.records.resize(4096, [1.; 4]);
    let child_records = child.records.as_ptr();
    scratch.recycle(child);

    assert_eq!(parent.vertices[0].slot, 3);
    assert_eq!(parent.records, [[3.; 4]]);
    parent.records.push([4.; 4]);
    let parent_records = parent.records.as_ptr();
    scratch.recycle(parent);

    let parent = scratch.take();
    let mut child = scratch.take();
    assert_eq!(parent.records.as_ptr(), parent_records);
    assert_eq!(child.records.as_ptr(), child_records);
    child.records.push([2.; 4]);
    assert_eq!(child.records, [[2.; 4]]);
    assert!(parent.records.is_empty());
}

#[test]
fn limit_idle_capacity_even_when_lengths_are_small() {
    let mut scratch = CanvasScratch::default();
    scratch.recycle(Draws::default());
    assert!(scratch.idle.is_empty());

    for i in 0..MAX_IDLE_PASSES + 1 {
        scratch.recycle(batch(i as u32));
    }
    assert_eq!(scratch.idle.len(), MAX_IDLE_PASSES);

    let large = MAX_IDLE_BYTES / size_of::<[f32; 4]>() / 2 + 1;
    for _ in 0..2 {
        scratch.recycle(Draws {
            records: Vec::with_capacity(large),
            ..Default::default()
        });
    }
    assert_eq!(scratch.idle.len(), 1);
    let cached = scratch.idle[0].records.as_ptr();

    scratch.recycle(Draws {
        vertices: Vec::with_capacity(MAX_IDLE_BYTES / size_of::<CanvasVertex>() + 1),
        ..Default::default()
    });
    assert_eq!(scratch.take().records.as_ptr(), cached);
    assert!(scratch.idle.is_empty());
}
