import assert from "node:assert/strict";

/** Real transport drivers reuse the same independently projected palette assertions. */
export async function exerciseSkeletonPalettes(
  call: <T>(name: string, args?: readonly unknown[]) => Promise<T>,
  capture: (label: string) => Promise<void>,
) {
  const large = await call<{
    count: number;
    skeletonBytes: number;
    poseBytes: number;
    messageBytes: number;
  }>("largeRigEncoding");
  assert.equal(large.count, 30_000);
  assert.ok(large.skeletonBytes > large.messageBytes);
  assert.ok(large.poseBytes > large.messageBytes);
  const uploads = await call<{ rejected: { status: string } }>(
    "uploadedFourJointScene",
  );
  assert.equal(uploads.rejected.status, "failed");
  await capture("high-ordinals");
  // Normalized weights [1/8,1/4,3/8,1/4] independently put the first
  // center at (0.1,1.125), the reordered/translated second at (1.1,0.625).
  assert.deepEqual(
    await call("pixel", ["high-ordinals", 210, 138]),
    [0, 255, 0],
  );
  assert.deepEqual(
    await call("pixel", ["high-ordinals", 310, 188]),
    [0, 0, 255],
  );
  assert.deepEqual(
    await call("pixel", ["high-ordinals", 210, 250]),
    [10, 14, 20],
  );
  await call("recover", [2]);
  await capture("high-ordinals-recovered");
  assert.equal(
    await call("regionDifference", [
      "high-ordinals",
      "high-ordinals-recovered",
      0,
      400,
    ]),
    0,
  );
}
