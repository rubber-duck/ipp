"""Target-independent immutable IPP asset encoders; no Blender objects escape."""

import json
import math
import struct

# The add-on ships without a generated contract, so this copies ipp-core's MAX_SKIN_JOINTS
# (services/asset_management/mod.rs); tools/check_repo.py compares the two.
MAX_SKIN_JOINTS = 32


def floats(values):
    values = tuple(values)
    if not all(math.isfinite(v) for v in values):
        raise ValueError("Non-finite asset value")
    return struct.pack(f"<{len(values)}f", *values)


def mesh_asset(positions, normals, uvs, joints, weights, *, colors=None, indices=None):
    """Encode indexed triangles or, by default, expanded triangle corners."""
    count = len(positions)
    if not 0 < count <= 65536:
        raise ValueError("Mesh requires 1..65536 vertices")
    if indices is None:
        indices = range(count)
    elif any(index < 0 or index >= count for index in indices):
        raise ValueError("Mesh index outside vertex range")
    if not len(indices) or len(indices) % 3:
        raise ValueError("Mesh requires complete triangles")
    streams = [(0, 1, floats(v for p in positions for v in p))]
    if colors is not None:
        if len(colors) != count:
            raise ValueError("Mesh color count must match positions")
        streams.append((1, 1, floats(v for color in colors for v in color)))
    if uvs:
        streams.append((2, 2, floats(v for p in uvs for v in p)))
    streams.append((4, 1, floats(v for p in normals for v in p)))
    if joints:
        streams.extend(
            [
                (5, 4, bytes(v for p in joints for v in p)),
                (6, 5, floats(v for p in weights for v in p)),
            ]
        )
    header = b"IPPM" + struct.pack("<4I", 3, count, len(indices), len(streams))
    descriptors = b"".join(
        struct.pack("<BBHI", sem, fmt, 0, len(data)) for sem, fmt, data in streams
    )
    index_data = struct.pack(f"<{len(indices)}H", *indices)
    return header + descriptors + b"".join(data for _, _, data in streams) + index_data


def joint_values(trs):
    return (*trs["translation"], *trs["rotation"], *trs["scale"])


def skeleton_asset(parents, rests):
    if not rests:
        raise ValueError("Skeleton requires at least one joint")
    return (
        b"IPPS"
        + struct.pack("<II", 1, len(rests))
        + b"".join(
            struct.pack("<I", 0xFFFFFFFF if parent is None else parent)
            + floats(joint_values(rest))
            for parent, rest in zip(parents, rests, strict=True)
        )
    )


def pose_asset(poses):
    return (
        b"IPPP"
        + struct.pack("<II", 1, len(poses))
        + b"".join(floats(joint_values(p)) for p in poses)
    )


def skin_asset(matrices, joints):
    if not 1 <= len(joints) <= MAX_SKIN_JOINTS:
        raise ValueError("Mesh skin palette requires 1..32 joints")
    return (
        b"IPPB"
        + struct.pack("<II", 1, len(matrices))
        + b"".join(
            struct.pack("<I", index)
            + floats(matrix[row][column] for column in range(4) for row in range(4))
            for index, matrix in zip(joints, matrices, strict=True)
        )
    )


def texture_asset(width, height, rgba):
    return b"IPPT" + struct.pack("<III", 3, width, height) + rgba


def clip_asset(clip):
    return json.dumps(clip, allow_nan=False, separators=(",", ":")).encode()
