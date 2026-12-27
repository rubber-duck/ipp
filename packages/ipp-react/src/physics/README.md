# Physics scene declarations

Use `sceneWorldOptions({ physics: true })` when creating a React scene World. A custom System selection can include `ipp.physics` and `ipp.hierarchy` directly. Import the declarations from `@ipp/react`.

```tsx
<Entity id="crate">
  <Transform y={2} />
  <PhysicsRigidBody kind="dynamic" />
  <PhysicsCollider shape={{ kind: "cuboid", half: [0.5, 0.5, 0.5] }} />
  <MeshInstance source="ipp://mesh/cube?width=1&height=1&length=1" />
</Entity>
```

A collider attaches to the rigid body on its entity by default. On a separate entity, pass `body="crate"` and an optional body-local position and quaternion. This permits several individually editable colliders on one body. Body roots use unit scale. Shape dimensions are in metres and body angular velocity is in radians per second. Either a scene entity name or a live handle can identify a joint endpoint, a collider owner or a soft particle's source.

```tsx
<Entity id="hinge">
  <PhysicsJoint body1="frame" body2="door" joint={{ kind: "hinge", anchor2: [-0.5, 0, 0] }} />
</Entity>
<Entity id="rope">
  <PhysicsSoftBody lattice={{ vertices: [[0, 1, 0], [0.5, 1, 0]], edges: [[0, 1]], pinned: [0] }} />
</Entity>
<Entity id="tip">
  <PhysicsParticlePoint body="rope" particle={1} />
  <MeshInstance source="ipp://mesh/sphere?radius=0.05" />
</Entity>
```

The hinge turns around joint-frame X. Rotate the two local frames to align another axis. The soft lattice uses World-space initial coordinates. A particle point writes its solved position to the point entity's Transform. Replacing the lattice starts a fresh simulation. Removing declarations through a new render or `root.clear()` releases their bodies, shapes and joints.

[Declaration types](types.ts) specify built-in collision geometry, joint limits and motors, multibody selection and lattice topology. [Runtime behavior and coverage](../../../../crates/ipp-core/src/world/systems/physics/README.md) describes the prototype boundaries.

## Events, queries and held inputs

Set `events` on a collider whose contact or sensor transitions matter. Mount `usePhysicsCollisions` in the same World. Each callback receives a bounded page of ordered edges with a completed World tick, the fixed substep within it, and both collider entity IDs. Compare the IDs with the handles returned by `useWorld().resolveEntity(...)` after the scene commit. Changes that start and stop within one Host frame remain distinct. Removing the observing React component detaches its listener.

```tsx
function Controls() {
  const query = usePhysicsQuery();
  usePhysicsCollisions(({ tick, events }) => recordContacts(tick, events));

  async function sampleGround() {
    const { tick, results: [floor, obstacles] } = await query([
      { op: { kind: "ray", origin: [0, 3, 0], direction: [0, -1, 0], distance: 6 }, excludeSensors: true },
      { op: { kind: "overlap", position: [0, 1, 0], shape: { kind: "ball", radius: 0.4 } } },
    ]);
    showGround(tick, floor[0]?.point, obstacles);
  }

  return <SceneControls onInspect={sampleGround} />;
}
```

A batch contains one to 32 rays, nearest-point projections, shape sweeps or shape overlaps. All operations observe one World and return in request order. A miss produces an empty hit list. Overlap results are ordered by collider ID and reject the batch when more than 32 colliders intersect. Filters accept collision group masks and sensor exclusion. Ray and sweep directions are normalized and distances are in metres. Concurrent batches have independent promises. A rejected query rejects its own promise.

| Declaration | Host-side input and output |
| --- | --- |
| `PhysicsCharacterController` | Put a position-kinematic rigid body and its collider on the same entity. Set `velocity` in World metres per second. Optional `gravity` adds fixed-step vertical motion. Observe `grounded`, `jumping` or `vertical_speed` with `useField`. |
| `PhysicsVehicleController` | Put wheels on a dynamic chassis and give each its chassis-local connection, suspension length, radius and drive/steer roles. Chassis axes default to Y-up and Z-forward. The vehicle holds `engineForce`, `steering` and `brake`. Observe the wheel-ground contact count through `contacts`. |
| `PhysicsPoseController` | Set a dynamic body's target position and optional rotation. Proportional, integral and derivative gains tune Rapier's correction. Zero integral gain gives a PD drive. |

Change a prop when its intent changes. The Host applies it on every fixed step until the next commit. Use the ordinary field watch for sampled controller state.

## Deforming a mesh

Put `<PhysicsSoftSkin body="fabric" />` beside a weighted `MeshInstance` on a root entity with an identity Transform. Author the mesh vertices and the lattice rest positions in the same World frame. Mesh joint slot zero follows particle zero, slot one follows particle one, and so on, up to IPP's 32-slot palette. Vertices blend up to four particle displacements with their existing mesh weights. Pinned particles keep their vertices anchored. The Host publishes the completed palette through the normal rendering path. React only sends the lattice, mesh and binding declarations.

The [React interaction scene](../../../../tests/react/scenarios/physics-interactions.tsx) mounts the hooks, drives the controllers, issues concurrent queries and captures a pinned weighted triangle before and after deformation.

## Contact forces, nonlinear casts and tearing

Set `contactForceThreshold` on a collider in Newtons and subscribe with `usePhysicsContactForces`. A contact against a deformable surface identifies its owning soft-body entity. Each sample includes both entity IDs in Rapier's force-vector order, a total force vector, the sum of individual magnitudes, and the strongest contact's direction and magnitude.

A `nonlinearSweep` in `usePhysicsQuery` accepts a World-space starting pose, linear velocity in metres per second, angular velocity in radians per second, an optional shape-local pivot, and an interval in seconds. A hit reports `timeOfImpact` measured from the starting pose and the linear travel of the pivot as `distance`. A purely rotating shape can hit with zero linear travel.

Mount `PhysicsSoftSurface` on its own identity-transform root entity beside the desired material. It supplies the mesh and draws one unit triangle per live boundary face, including faces exposed inside a torn volume. Rendering uses the current positions and connectivity from every fragment each frame. Draw preparation grows with face count. The weighted skin binding retains its authored topology and follows its original particles through a split.

```tsx
function SheetControls() {
  const edit = usePhysicsSoftEdit();
  const world = useWorld();
  usePhysicsTears(({ tick, events }) => recordFractures(tick, events));

  async function cut() {
    const sheet = world.resolveEntity("sheet");
    await edit(sheet, { kind: "cut", blade: [[-3, 0, -2], [3, 0, -2], [0, 0, 3]] });
  }

  return <SceneControls onCut={cut} />;
}
```

A geometric cut uses a World-space triangle. Rapier splits surfaces and volumes along existing facets and inserts particles where a cut crosses a segment. An indexed `tear` takes edge and cell ordinals for one piece and its owner's current topology revision (initially zero). Successful edits resolve with the completed World tick, the revision produced by that edit and its live piece count. Use the returned revision to sequence dependent edits. A missed cut or obsolete index revision rejects its own promise. The event identifies the original piece, the new revision, and the total live pieces, particles and boundary triangles. Piece zero is the original body and additional ordinals follow split order. A substep of zero identifies an explicit edit. Material-driven fractures carry their fixed substep. Removing the lattice removes every piece.

To refine a live triangular or tetrahedral piece, submit `{ kind: "remesh", piece, revision }`. IPP inserts a particle at each element centroid. It transfers particle mass, motion, pins, attachments and material history. Child tetrahedra inherit their parent’s plastic stretch. Resetting plasticity after refinement restores the original material reference. The receipt supplies the new topology revision.

For automatic fracture, supply `lattice.tearing` with a strain threshold or a force threshold and optional smoothing and piece limits. For implicit volumetric FEM, supply tetrahedral `cells` and `fem` with a `corotational` or `neoHookean` material, Young's modulus and Poisson's ratio. The [React tearing scene](../../../../tests/react/scenarios/physics-tearing.tsx) captures the opened sheet and measures a pinned FEM tetrahedron under gravity.

## Plastic materials

Set `lattice.plasticity.edges` or `lattice.plasticity.cells` to configure the yield threshold, creep per second and maximum permanent set. Edges additionally accept `direction` of `"tension"`, `"compression"` or `"both"`. Dihedral bending uses the edge settings in radians. Set `fem` for implicit FEM or `elasticity` for constraint-based elastic tetrahedra. Both accept the same material and support cell flow. The scalar fields `edge_set`, `bend_set` and `cell_set` on `PhysicsSoftBody` report the largest absolute permanent length strain, bend angle and plastic cell deformation over all surviving pieces. Observe any of them with `useField`.

The asynchronous soft-edit hook can pin an original particle to a World-space target or release it with `target: null`. A `setPlasticity` edit applies new parameters to every piece of a live body. Passing `material: null` stops further flow and retains the existing deformation. A `resetPlasticity` edit restores Rapier's original rest quantities and wakes the pieces. A load that continues past yield can cause new flow. Both edits acknowledge their completed tick and preserve the topology revision. An indexed particle edit can target a newly refined vertex by passing its piece and topology revision in `local`.

## Custom shapes and runtime callbacks

```tsx
const ledge = taperedPrism({
  profile: [[-1, -0.5], [1, -0.5], [1, 0.5], [-1, 0.5]],
  height: 0.4,
  topScale: 0.65,
});

function Ledge() {
  usePhysicsCallbacks(({ tick, events }) => recordPhysics(tick, events));
  return (
    <Entity id="ledge">
      <Transform />
      <PhysicsRigidBody kind="fixed" />
      <PhysicsCollider shape={ledge} callback={contactRules({ contact: "solve", friction: 0.6 })} />
    </Entity>
  );
}
```

A custom shape has the form `{ kind: "custom", name, parameters }`. Use it for a collider, a compound child or a batched shape query. The standard `ipp.taperedPrism` computes the convex hull between two XZ profiles and supplies exact polyhedral mass, contact, ray and projection geometry. The upper profile can be scaled and offset. Host distributions can register more names and supply a native dispatcher for shape-specific pair algorithms on their Physics System factory. The same names must be compiled into each Host that receives the scene.

A collider callback is a named native program with JSON construction parameters. The built-in `contactRules` can select the peer's membership bits, solve a contact, detect contact without rigid impulses, reject a contact or sensor intersection, override rigid-contact friction or restitution, and sample collider height or body speed before and after each fixed step. Each collider has its own program instance. When both endpoints install callbacks, filters combine by intersection and modifiers run in ascending entity order. Filtering observations report each owner's decision. The built-in modifier reports the applied restitution when supplied, otherwise the applied friction.

`usePhysicsCallbacks` receives completed-frame pages with a tick, fixed substep, owner, peer where applicable, and a typed phase result. These listeners observe the decision after simulation. Custom native programs may use Rapier's mutable rigid or soft contact context during the step. The [React extension scene](../../../../tests/react/scenarios/physics-extensions.tsx) exercises the registered shape in casts and contacts, passes a falling body through a rejected contact, and captures a plastic material after release and reset.

## Solver controls and readback

For a walking character, set `options={{ gravity: 9.81 }}`, hold the desired horizontal velocity and send `await apply(actor, { kind: "characterJump", speed: 3 })` from `usePhysicsAction()` on a jump press. The Host accepts a launch only while grounded. Gravity acts opposite the configured up axis, and the controller sweeps its collider every physics step. The jump ends on contact with the ground.Use the resulting jump state to drive airborne animations.

Author body and collider properties with their typed `options`. A standalone collider uses a World-space pose. Character options include slope handling, autostep, snap, hit reporting and push mass. Character and suspension queries accept group masks and body-kind exclusions. Vehicles accept chassis axes, individual wheel tuning and control values. Pose controllers accept per-axis gains, an axis mask and target velocities. A joint endpoint may reference a soft body with `piece1` and `cluster1` or their second-endpoint counterparts.

Use `usePhysicsWorldSettings` for World-wide settings, `usePhysicsAction` for ordered loads and controller or articulation commands, and `usePhysicsRead` for observations. Each read resolves a typed tuple at one completed tick. Entity references carry their full generation. One rejected request leaves other pending requests independently correlated. The Host advances the clock and runs all simulation hooks.

```tsx
const configure = usePhysicsWorldSettings();
const apply = usePhysicsAction();
const read = usePhysicsRead();

async function launch(body: bigint) {
  await configure({ gravity: [0, -3, 0], solverIterations: 8 });
  const applied = await apply(body, { kind: "load", mode: "impulse", value: [2, 0, 0] });
  const { tick, results: [motion] } = await read([{ kind: "body", target: body }]);
  return { applied: applied.tick, sampled: tick, velocity: motion.velocity };
}
```

Use `rayAll` for ordered hits, `projectFeature` for feature identity, or `aabb` for conservative broad-phase candidates. Use masks, body kinds, entity inclusions and exclusions, or a query predicate registered in the Host. Spatial batches accept up to 32 operations and each operation returns up to 32 hits. A soft read accepts an offset and up to 128 elements. Observe the returned topology revision when joining pages.

[Typed operations and results](../../../ipp-client/src/physics-types.ts) · [Real React controls scene](../../../../tests/react/scenarios/physics-controls.tsx)

## World save and restore

Use the ordinary Host `saveWorld` and `loadWorld` operations to continue a simulated scene. The snapshot retains each soft body’s torn and refined pieces, original particle bindings, positions, velocities, pins, forces and permanent deformation. On load, resolve entities in the new session before issuing actions. A piece index paired with its saved topology revision still identifies that piece. The restored World resumes on its Host clock. [Rendering scenario](../../../../tests/react/scenarios/physics-restore.tsx)
