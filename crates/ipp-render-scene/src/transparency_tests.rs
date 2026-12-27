use super::*;
use ipp_core::{EntityId, HostRuntime};

fn at(z: f32) -> [f32; 16] {
    let mut model = [0.; 16];
    for i in [0, 5, 10, 15] {
        model[i] = 1.;
    }
    model[14] = z;
    model
}

#[test]
fn interleaves_spatial_children_and_preserves_world_particle_and_publication_ties() {
    use Blended::*;
    let mut host = HostRuntime::new();
    let mut entity = || {
        let id = host.create_world(Default::default(), &[]).unwrap();
        RenderEntity {
            world: host.world_ref(id).unwrap(),
            entity: EntityId::from_bits(1),
            incarnation: 7,
        }
    };
    let parent = entity();
    let child = entity();
    let sprite = |id| {
        Some(ParticleRenderData {
            id,
            sprite: true,
            additive: false,
            velocity_aligned: false,
            opacity: 0.5,
            velocity: [0.; 3],
        })
    };

    let ordered = |mesh_z, surface_z| {
        let mut order = Transparency::new(at(0.));
        order.push(at(2.), child, sprite(5), Sprite(0));
        order.push(at(mesh_z), child, None, Mesh(0));
        order.push(at(2.), child, sprite(2), Sprite(1));
        order.push(at(2.), parent, None, Plot(2));
        order.push(at(2.), parent, None, Plot(1));
        order.push(at(surface_z), parent, None, Surface(1));
        order.push(at(2.), parent, None, Surface(0));
        order.ordered().collect::<Vec<_>>()
    };
    assert_eq!(
        ordered(1., 3.),
        [
            Surface(1),
            Surface(0),
            Plot(2),
            Plot(1),
            Sprite(1),
            Sprite(0),
            Mesh(0)
        ]
    );
    assert_eq!(
        ordered(3., 1.),
        [
            Mesh(0),
            Surface(0),
            Plot(2),
            Plot(1),
            Sprite(1),
            Sprite(0),
            Surface(1)
        ]
    );
}
