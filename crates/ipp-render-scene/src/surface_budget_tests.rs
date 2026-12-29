use super::*;
use ipp_core::systems::{
    canvas::CanvasAffine,
    surface::{FlatSurface, SurfaceCache},
};

fn request(id: u64, score: f64, pixels: u64) -> SurfaceRequest<()> {
    SurfaceRequest {
        size: [pixels as u32, 1],
        pixels,
        content: Some(()),
        required: false,
        score,
        key: (WorldId(7), EntityId::from_bits(id)),
        admitted: true,
    }
}

#[test]
fn ranking_by_clipped_coverage_and_priority_preserves_visit_order() {
    let policy = SurfaceCachePolicy::new(&SurfaceCache::default()).unwrap();
    let mut model = CanvasAffine::IDENTITY.matrix();
    let (size, full) =
        projected_footprint(&FlatSurface::default(), 0., model, [128; 2], policy).unwrap();
    model[12] = 1.;
    let (edge_size, half) =
        projected_footprint(&FlatSurface::default(), 0., model, [128; 2], policy).unwrap();
    assert_eq!(size, edge_size);
    assert_eq!((full, half), (0.25, 0.125));

    for (weight, selected) in [(1., 1), (3., 2)] {
        let edge_policy = SurfaceCachePolicy {
            allocation_priority: weight,
            ..policy
        };
        let mut requests = [
            SurfaceRequest::new(
                (WorldId(7), EntityId::from_bits(2)),
                edge_size,
                half,
                edge_policy,
                false,
                false,
                Some(()),
            ),
            SurfaceRequest::new(
                (WorldId(7), EntityId::from_bits(1)),
                size,
                full,
                policy,
                false,
                false,
                Some(()),
            ),
        ];
        let bytes = (size[0] * size[1] * 4) as usize;
        admit(&mut requests, |request| Some(request), 0, bytes);
        assert_eq!(requests[0].key.1, EntityId::from_bits(2));
        assert_eq!(requests[1].key.1, EntityId::from_bits(1));
        assert_eq!(requests[0].admitted, selected == 2);
        assert_eq!(requests[1].admitted, selected == 1);
        admit(&mut requests, |request| Some(request), 0, bytes * 2);
        assert!(requests.iter().all(|request| request.admitted));
    }
}

#[test]
fn stable_identity_breaks_ties_and_smaller_requests_can_fill_gaps() {
    for ids in [[3, 2, 1], [1, 2, 3]] {
        let mut requests = ids.map(|id| {
            request(
                id,
                1.,
                if id == 1 {
                    100
                } else {
                    8
                },
            )
        });
        admit(&mut requests, |request| Some(request), 0, 32);
        for request in &requests {
            assert_eq!(request.admitted, request.key.1 == EntityId::from_bits(2));
        }
    }
}

#[test]
fn required_images_reserve_working_storage_before_optional_caches() {
    let mut requests = [request(1, 1., 10), request(2, 0.1, 20)];
    requests[1].required = true;
    admit(
        &mut requests,
        |request| Some(request),
        TARGET_PIXELS - 24,
        40,
    );
    assert!(!requests[0].admitted);
    assert!(requests[1].admitted);

    let mut requests = [request(1, 1., 10), request(2, 0.1, 20)];
    requests[1].required = true;
    admit(&mut requests, |request| Some(request), 0, 0);
    assert!(!requests[0].admitted);
    assert!(requests[1].admitted);
}
