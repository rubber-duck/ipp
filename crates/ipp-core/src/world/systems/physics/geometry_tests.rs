use super::shape;
use rapier3d::parry::shape::ShapeType::*;
use serde_json::json;

#[test]
fn every_builtin_3d_shape_builds_the_corresponding_rapier_type() {
    let vertices = [[0, 0, 0], [1, 0, 0], [0, 1, 0], [0, 0, 1]];
    let triangle = json!({"kind":"triangle","a":vertices[0],"b":vertices[1],"c":vertices[2]});
    let shapes = [
        (json!({"kind":"ball","radius":1}), Ball),
        (json!({"kind":"cuboid","half":[1,2,3]}), Cuboid),
        (
            json!({"kind":"capsule","a":vertices[0],"b":vertices[1],"radius":1}),
            Capsule,
        ),
        (
            json!({"kind":"segment","a":vertices[0],"b":vertices[1]}),
            Segment,
        ),
        (triangle.clone(), Triangle),
        (
            json!({"kind":"voxels","size":[1,1,1],"cells":[[0,0,0],[1,0,0]]}),
            Voxels,
        ),
        (
            json!({"kind":"trimesh","vertices":vertices,"triangles":[[0,1,2]]}),
            TriMesh,
        ),
        (
            json!({"kind":"polyline","vertices":vertices,"segments":[[0,1]]}),
            Polyline,
        ),
        (json!({"kind":"halfspace","normal":[0,1,0]}), HalfSpace),
        (
            json!({"kind":"heightfield","rows":2,"columns":2,"heights":[0,1,2,3],"scale":[1,1,1]}),
            HeightField,
        ),
        (
            json!({"kind":"compound","parts":[{"shape":triangle.clone(),"position":[1,2,3]}]}),
            Compound,
        ),
        (
            json!({"kind":"convex","vertices":vertices}),
            ConvexPolyhedron,
        ),
        (
            json!({"kind":"cylinder","half_height":1,"radius":1}),
            Cylinder,
        ),
        (json!({"kind":"cone","half_height":1,"radius":1}), Cone),
        (
            json!({"kind":"cuboid","half":[1,1,1],"border":0.1}),
            RoundCuboid,
        ),
        (
            json!({"kind":"triangle","a":vertices[0],"b":vertices[1],"c":vertices[2],"border":0.1}),
            RoundTriangle,
        ),
        (
            json!({"kind":"cylinder","half_height":1,"radius":1,"border":0.1}),
            RoundCylinder,
        ),
        (
            json!({"kind":"cone","half_height":1,"radius":1,"border":0.1}),
            RoundCone,
        ),
        (
            json!({"kind":"convex","vertices":vertices,"border":0.1}),
            RoundConvexPolyhedron,
        ),
    ];
    for (declaration, expected) in shapes {
        let built = shape(&declaration.to_string(), &Default::default()).unwrap();
        assert_eq!(built.shape_type(), expected, "{declaration}");
    }
}

#[test]
fn malformed_geometry_is_rejected_before_solver_admission() {
    for declaration in [
        json!({"kind":"ball","radius":-1}),
        json!({"kind":"halfspace","normal":[0,0,0]}),
        json!({"kind":"heightfield","rows":2,"columns":7,"heights":[1],"scale":[1,1,1]}),
        json!({"kind":"trimesh","vertices":[[0,0,0]],"triangles":[[0,1,2]]}),
        json!({"kind":"compound","parts":[]}),
        json!({"kind":"compound","parts":[{"shape":{"kind":"polyline","vertices":[[0,0,0],[1,0,0]],"segments":[[0,1]]}}]}),
        json!({"kind":"custom"}),
    ] {
        assert!(
            shape(&declaration.to_string(), &Default::default()).is_err(),
            "{declaration}"
        );
    }
}
