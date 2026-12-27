use super::*;
use std::cell::Cell;

struct Upload;

impl MeshUpload for Upload {
    type Device = Cell<usize>;

    fn debug(attempts: &Self::Device, vertices: &[MeshVertex], indices: &[u16]) -> Option<Self> {
        assert!(!vertices.is_empty() && !indices.is_empty());
        attempts.set(attempts.get() + 1);
        (attempts.get() > 1).then_some(Self)
    }

    fn plot(attempts: &Self::Device, _: &PlotMesh, indices: &[u16], _: PlotLayout) -> Option<Self> {
        assert_eq!(indices, [0, 1, 2]);
        attempts.set(attempts.get() + 1);
        (attempts.get() > 1).then_some(Self)
    }

    fn reordered(&self, _: &Self::Device, _: &[u16]) -> Option<Self> {
        unreachable!("opaque uploads keep the original order")
    }
}

#[test]
fn failed_uploads_retry_and_successes_follow_source_lifetimes() {
    let mut meshes = DerivedMeshes::<Upload>::default();
    let attempts = Cell::new(0);
    let visual = GeometryPrimitiveVisual::default();
    assert!(meshes.debug(&attempts, &visual, 1).is_none());
    assert!(meshes.debug(&attempts, &visual, 2).is_some());
    assert!(meshes.debug(&attempts, &visual, 3).is_some());
    assert_eq!(attempts.get(), 2);
    meshes.retain(5);
    assert_eq!(meshes.debug.len(), 1);
    meshes.retain(6);
    assert!(meshes.debug.is_empty());

    attempts.set(0);
    let geometry = Arc::new(PlotPreparedGeometry {
        meshes: vec![PlotMesh {
            positions: vec![[0.; 3]; 3],
            indices: vec![0, 1, 2],
            ..Default::default()
        }],
        ..Default::default()
    });
    for expected in [false, true, true] {
        assert_eq!(
            meshes
                .plot_mesh(
                    &attempts,
                    &geometry,
                    0,
                    PlotMeshVariant::Default,
                    false,
                    None
                )
                .is_some(),
            expected
        );
    }
    assert_eq!(attempts.get(), 2);
    drop(geometry);
    meshes.retain(7);
    assert!(meshes.plots.is_empty());
}

#[derive(Default)]
struct PlotDevice {
    uploads: Cell<usize>,
    reorders: Cell<usize>,
    fail_next: Cell<bool>,
}

#[derive(Clone)]
struct PlotBuffers {
    vertices: usize,
    indices: Arc<[u16]>,
}

impl MeshUpload for PlotBuffers {
    type Device = PlotDevice;

    fn debug(_: &PlotDevice, _: &[MeshVertex], _: &[u16]) -> Option<Self> {
        unreachable!()
    }

    fn plot(
        device: &PlotDevice,
        mesh: &PlotMesh,
        indices: &[u16],
        layout: PlotLayout,
    ) -> Option<Self> {
        assert_eq!(plot_indices(mesh, layout.variant), Some(indices));
        device.uploads.set(device.uploads.get() + 1);
        Some(Self {
            vertices: device.uploads.get(),
            indices: Arc::from(indices),
        })
    }

    fn reordered(&self, device: &PlotDevice, indices: &[u16]) -> Option<Self> {
        device.reorders.set(device.reorders.get() + 1);
        (!device.fail_next.replace(false)).then(|| Self {
            vertices: self.vertices,
            indices: Arc::from(indices),
        })
    }
}

fn layers() -> Arc<PlotPreparedGeometry> {
    Arc::new(PlotPreparedGeometry {
        meshes: vec![PlotMesh {
            positions: vec![
                [0., 0., 1.],
                [1., 0., 1.],
                [0., 1., 1.],
                [0., 0., 3.],
                [1., 0., 3.],
                [0., 1., 3.],
            ],
            indices: vec![0, 1, 2, 3, 4, 5],
            material: Some(ipp_core::systems::plot::PlotMeshMaterial {
                data_indices: vec![2, 0, 1, 5, 3, 4],
                decoration_indices: vec![1, 2, 0, 4, 5, 3],
                ..Default::default()
            }),
            ..Default::default()
        }],
        ..Default::default()
    })
}

fn projection(z: f32) -> [f32; 16] {
    [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., z, 0., 0., 0., 0., 1.,
    ]
}

#[test]
fn simultaneous_views_keep_immutable_orders_and_reuse_vertex_uploads() {
    let mut meshes = DerivedMeshes::<PlotBuffers>::default();
    let device = PlotDevice::default();
    let source = layers();
    let draw = |meshes: &mut DerivedMeshes<PlotBuffers>, matrix| {
        meshes
            .plot_mesh(
                &device,
                &source,
                0,
                PlotMeshVariant::Default,
                false,
                Some(matrix),
            )
            .unwrap()
            .clone()
    };

    let front = draw(&mut meshes, projection(1.));
    let back = draw(&mut meshes, projection(-1.));
    assert_eq!(front.vertices, back.vertices);
    assert_eq!(&*front.indices, &[3, 4, 5, 0, 1, 2]);
    assert_eq!(&*back.indices, &source.meshes[0].indices);

    meshes.retain(2);
    let unchanged = draw(&mut meshes, projection(-1.));
    let moved = draw(&mut meshes, projection(2.));
    assert!(Arc::ptr_eq(&unchanged.indices, &back.indices));
    assert!(Arc::ptr_eq(&moved.indices, &front.indices));
    assert_eq!(device.uploads.get(), 1);
    assert_eq!(device.reorders.get(), 1);

    meshes.retain(3);
    let reversed = draw(
        &mut meshes,
        ipp_core::math::multiply(projection(2.), projection(-1.)),
    );
    assert!(Arc::ptr_eq(&reversed.indices, &back.indices));
    assert_eq!(&*front.indices, &[3, 4, 5, 0, 1, 2]);

    meshes.retain(4);
    assert_eq!(meshes.plots.values().next().unwrap().views.len(), 1);
    drop(source);
    meshes.retain(5);
    assert!(meshes.plots.is_empty());
}

#[test]
fn orders_follow_each_topology_and_failed_reorders_retry_without_vertex_uploads() {
    use PlotMeshVariant::{Data, Decoration};
    let mut meshes = DerivedMeshes::<PlotBuffers>::default();
    let device = PlotDevice::default();
    let source = layers();
    let mut draw = |variant, custom, projection| {
        meshes
            .plot_mesh(&device, &source, 0, variant, custom, projection)
            .cloned()
    };

    let opaque = draw(Data, true, None).unwrap();
    assert_eq!(&*opaque.indices, &[2, 0, 1, 5, 3, 4]);
    assert_eq!(device.reorders.get(), 0);

    let view = Some(projection(1.));
    device.fail_next.set(true);
    assert!(draw(Data, true, view).is_none());
    let painted = draw(Data, true, view).unwrap();
    assert_eq!(&*painted.indices, &[5, 3, 4, 2, 0, 1]);
    assert_eq!(device.uploads.get(), 2);
    assert_eq!(device.reorders.get(), 2);

    let fallback = draw(Data, false, view).unwrap();
    let decoration = draw(Decoration, false, view).unwrap();
    assert_ne!(painted.vertices, fallback.vertices);
    assert_eq!(painted.indices, fallback.indices);
    assert_eq!(&*decoration.indices, &[4, 5, 3, 1, 2, 0]);
    assert_eq!(&*opaque.indices, &[2, 0, 1, 5, 3, 4]);
}
