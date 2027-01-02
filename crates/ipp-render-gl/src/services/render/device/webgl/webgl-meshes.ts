import type { WebGlCommands } from "./webgl-types.js";
import type { WebGlPrograms } from "./webgl-programs.js";

type WebGlRenderMesh = {
  vao: WebGLVertexArrayObject;
  vertex: WebGLBuffer;
  color?: WebGLBuffer;
  normal?: WebGLBuffer;
  weight?: WebGLBuffer;
  index: WebGLBuffer;
  count: number;
  uv?: WebGLBuffer;
  skin?: [WebGLBuffer, WebGLBuffer];
};

/** Mesh, pose, skin and instance buffers live for one WebGL context. */
export function createWebGlMeshes(
  gl: WebGL2RenderingContext,
  device: WebGlCommands,
  shaders: WebGlPrograms,
  textures: ReadonlyMap<number, WebGLTexture>,
  cameraEffects: {
    readonly hdr: boolean;
    readonly gains: readonly [number, number];
    readonly mirrorDepth: WebGLTexture | null;
  },
) {
  const {
    invalidateSubmission,
    useProgram,
    bindVertexArray,
    checkDraw,
    check,
    id,
    buffer,
    floats,
    wholeFloats,
    status,
  } = device;
  const {
    programs,
    programInt,
    parameterLocation,
    matrixUniform,
    vector3Uniform,
  } = shaders;
  const meshes = new Map<number, WebGlRenderMesh>();
  let instanceCapacity = 0;
  function deleteMesh(mesh: WebGlRenderMesh): void {
    gl.deleteVertexArray(mesh.vao);
    gl.deleteBuffer(mesh.vertex);
    gl.deleteBuffer(mesh.index);
    if (mesh.color) gl.deleteBuffer(mesh.color);
    if (mesh.normal) gl.deleteBuffer(mesh.normal);
    if (mesh.skin) for (const value of mesh.skin) gl.deleteBuffer(value);
    if (mesh.weight) gl.deleteBuffer(mesh.weight);
    if (mesh.uv) gl.deleteBuffer(mesh.uv);
  }

  function createMesh(
    vptr: number,
    vertexCount: number,
    colorPointer: number,
    iptr: number,
    indexCount: number,
    normalPointer = 0,
    uvPointer = 0,
    weightPointer = 0,
  ): number {
    return status(() => {
      const vertices = floats(vptr >>> 0, (vertexCount >>> 0) * 3);
      const indices = new Uint16Array(
        buffer(iptr >>> 0, (indexCount >>> 0) * 2, 2),
        iptr >>> 0,
        indexCount >>> 0,
      );
      const vao = gl.createVertexArray();
      const vertex = gl.createBuffer();
      const index = gl.createBuffer();
      let uv: WebGLBuffer | null = null;
      let color: WebGLBuffer | null = null;
      let normal: WebGLBuffer | null = null;
      let weight: WebGLBuffer | null = null;
      let retained = false;
      try {
        if (!vao || !vertex || !index)
          throw new Error("WebGL mesh allocation failed");
        bindVertexArray(vao);
        gl.bindBuffer(gl.ARRAY_BUFFER, vertex);
        gl.bufferData(gl.ARRAY_BUFFER, vertices, gl.STATIC_DRAW);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, index);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, indices, gl.STATIC_DRAW);
        gl.enableVertexAttribArray(0);
        gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
        if (normalPointer !== 0) {
          normal = gl.createBuffer();
          if (!normal) throw new Error("WebGL normal allocation failed");
          gl.bindBuffer(gl.ARRAY_BUFFER, normal);
          gl.bufferData(
            gl.ARRAY_BUFFER,
            floats(normalPointer >>> 0, (vertexCount >>> 0) * 3),
            gl.STATIC_DRAW,
          );
          gl.enableVertexAttribArray(4);
          gl.vertexAttribPointer(4, 3, gl.FLOAT, false, 0, 0);
        }
        if (colorPointer !== 0) {
          color = gl.createBuffer();
          if (!color) throw new Error("WebGL color allocation failed");
          gl.bindBuffer(gl.ARRAY_BUFFER, color);
          gl.bufferData(
            gl.ARRAY_BUFFER,
            floats(colorPointer >>> 0, (vertexCount >>> 0) * 3),
            gl.STATIC_DRAW,
          );
          gl.enableVertexAttribArray(1);
          gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 0, 0);
        }
        if (uvPointer !== 0) {
          uv = gl.createBuffer();
          if (!uv) throw new Error("WebGL UV allocation failed");
          gl.bindBuffer(gl.ARRAY_BUFFER, uv);
          gl.bufferData(
            gl.ARRAY_BUFFER,
            floats(uvPointer >>> 0, (vertexCount >>> 0) * 2),
            gl.STATIC_DRAW,
          );
          gl.enableVertexAttribArray(2);
          gl.vertexAttribPointer(2, 2, gl.FLOAT, false, 0, 0);
        }
        if (weightPointer !== 0) {
          weight = gl.createBuffer();
          if (!weight) throw new Error("WebGL weight allocation failed");
          gl.bindBuffer(gl.ARRAY_BUFFER, weight);
          gl.bufferData(
            gl.ARRAY_BUFFER,
            new Uint8Array(
              buffer(weightPointer >>> 0, vertexCount >>> 0),
              weightPointer >>> 0,
              vertexCount >>> 0,
            ),
            gl.STATIC_DRAW,
          );
          gl.enableVertexAttribArray(3);
          gl.vertexAttribPointer(3, 1, gl.UNSIGNED_BYTE, true, 0, 0);
        }
        check();
        const handle = id();
        meshes.set(handle, {
          vao,
          vertex,
          index,
          count: indices.length,
          ...(color ? { color } : {}),
          ...(normal ? { normal } : {}),
          ...(weight ? { weight } : {}),
          ...(uv ? { uv } : {}),
        });
        retained = true;
        return handle;
      } finally {
        bindVertexArray(null);
        gl.bindBuffer(gl.ARRAY_BUFFER, null);
        if (!retained) {
          gl.deleteVertexArray(vao);
          gl.deleteBuffer(vertex);
          gl.deleteBuffer(index);
          gl.deleteBuffer(color);
          gl.deleteBuffer(normal);
          gl.deleteBuffer(weight);
          gl.deleteBuffer(uv);
        }
      }
    });
  }

  let instanceBuffer: WebGLBuffer | null = null;
  let instanceCount = 0;

  function drawMesh(
    programId: number,
    meshId: number,
    mvpPointer: number,
    materialPointer: number,
    textureId = 0,
    poseId = 0,
    poseWeight = 0,
  ): number {
    return status(() => {
      const program = programs.get(programId >>> 0);
      const mesh = meshes.get(meshId >>> 0);
      if (!program || !mesh) throw new Error("WebGL resource handle is stale");
      useProgram(program.object);
      matrixUniform(program.mvp, mvpPointer >>> 0, 16);
      vector3Uniform(program.material, materialPointer >>> 0, 3);
      programInt(
        program,
        parameterLocation(program, "u_ipp_hdr"),
        cameraEffects.hdr ? 1 : 0,
      );
      // A material can look different where the camera adds light to it.
      const effects = parameterLocation(program, "u_ipp_effects");
      if (effects) gl.uniform2f(effects, ...cameraEffects.gains);
      programInt(
        program,
        parameterLocation(program, "u_ipp_mirror"),
        cameraEffects.mirrorDepth ? 1 : 0,
      );
      matrixUniform(program.mvp, mvpPointer >>> 0, 16);
      vector3Uniform(program.material, materialPointer >>> 0, 3);
      if (program.texture) {
        // Camera depth uses the framework mesh sampler. Explicitly bind null
        // on ordinary custom draws, even when the mirror branch is inactive.
        // An integer atlas or an attached target can occupy unit 0 after a GUI draw.
        const texture =
          textureId === 0
            ? cameraEffects.mirrorDepth
            : textures.get(textureId >>> 0);
        if (texture === undefined)
          throw new Error("WebGL texture handle is stale");
        gl.activeTexture(gl.TEXTURE0);
        gl.bindSampler(0, null);
        gl.bindTexture(gl.TEXTURE_2D, texture);
        programInt(program, program.texture, 0);
      }
      const target = poseId !== 0 ? meshes.get(poseId >>> 0) : undefined;
      if (poseId !== 0 && !target)
        throw new Error("WebGL mesh pose handle is stale");
      bindVertexArray(mesh.vao);
      try {
        if (target) {
          gl.uniform1f(program.poseWeight!, poseWeight);
          gl.bindBuffer(gl.ARRAY_BUFFER, target.vertex);
          gl.enableVertexAttribArray(7);
          gl.vertexAttribPointer(7, 3, gl.FLOAT, false, 0, 0);
          if (mesh.normal && target.normal) {
            gl.bindBuffer(gl.ARRAY_BUFFER, target.normal);
            gl.enableVertexAttribArray(8);
            gl.vertexAttribPointer(8, 3, gl.FLOAT, false, 0, 0);
          }
        }
        if (instanceCount > 0) {
          gl.bindBuffer(gl.ARRAY_BUFFER, instanceBuffer);
          for (let slot = 9; slot < 14; slot++) {
            gl.enableVertexAttribArray(slot);
            gl.vertexAttribPointer(
              slot,
              4,
              gl.FLOAT,
              false,
              80,
              (slot - 9) * 16,
            );
            gl.vertexAttribDivisor(slot, 1);
          }
          gl.drawElementsInstanced(
            gl.TRIANGLES,
            mesh.count,
            gl.UNSIGNED_SHORT,
            0,
            instanceCount,
          );
          gl.bindBuffer(gl.ARRAY_BUFFER, mesh.vertex);
          for (let slot = 9; slot < 14; slot++) {
            gl.vertexAttribDivisor(slot, 0);
            gl.disableVertexAttribArray(slot);
            gl.vertexAttribPointer(slot, 3, gl.FLOAT, false, 0, 0);
          }
        } else {
          gl.drawElements(gl.TRIANGLES, mesh.count, gl.UNSIGNED_SHORT, 0);
        }
      } finally {
        if (target) {
          // Disabling alone retains the target buffer in the VAO. Replace both
          // pointers before a target resource may unload or be replaced.
          gl.bindBuffer(gl.ARRAY_BUFFER, mesh.vertex);
          for (const slot of [7, 8]) {
            gl.vertexAttribPointer(slot, 3, gl.FLOAT, false, 0, 0);
            gl.disableVertexAttribArray(slot);
          }
          gl.bindBuffer(gl.ARRAY_BUFFER, null);
        }
      }
      checkDraw();
      return 1;
    });
  }

  const imports = {
    mesh_skin(
      meshId: number,
      indicesPointer: number,
      weightsPointer: number,
      count: number,
    ): number {
      return status(() => {
        const mesh = meshes.get(meshId >>> 0);
        if (!mesh || mesh.skin) throw new Error("Invalid mesh skin attachment");
        const indices = gl.createBuffer();
        const weights = gl.createBuffer();
        let retained = false;
        try {
          if (!indices || !weights)
            throw new Error("WebGL skin allocation failed");
          bindVertexArray(mesh.vao);
          gl.bindBuffer(gl.ARRAY_BUFFER, indices);
          gl.bufferData(
            gl.ARRAY_BUFFER,
            new Uint8Array(
              buffer(indicesPointer >>> 0, (count >>> 0) * 4),
              indicesPointer >>> 0,
              (count >>> 0) * 4,
            ),
            gl.STATIC_DRAW,
          );
          gl.enableVertexAttribArray(5);
          gl.vertexAttribPointer(5, 4, gl.UNSIGNED_BYTE, false, 0, 0);
          gl.bindBuffer(gl.ARRAY_BUFFER, weights);
          gl.bufferData(
            gl.ARRAY_BUFFER,
            floats(weightsPointer >>> 0, (count >>> 0) * 4),
            gl.STATIC_DRAW,
          );
          gl.enableVertexAttribArray(6);
          gl.vertexAttribPointer(6, 4, gl.FLOAT, false, 0, 0);
          check();
          mesh.skin = [indices, weights];
          retained = true;
          return 1;
        } finally {
          bindVertexArray(null);
          gl.bindBuffer(gl.ARRAY_BUFFER, null);
          if (!retained) {
            gl.deleteBuffer(indices);
            gl.deleteBuffer(weights);
          }
        }
      });
    },
    set_skin_palette(
      programId: number,
      pointer: number,
      count: number,
    ): number {
      return status(() => {
        const program = programs.get(programId >>> 0);
        if (!program || count < 1 || count > 32)
          throw new Error("Invalid skin palette");
        if (!program.joints) return 1;
        useProgram(program.object);
        matrixUniform(program.joints, pointer >>> 0, count * 16);
        checkDraw();
        return 1;
      });
    },
    draw_pose: drawMesh,
    create_mesh: createMesh,
    draw: drawMesh,
    set_instances: (pointer: number, count: number) =>
      status(() => {
        pointer >>>= 0;
        count >>>= 0;
        instanceCount = count;
        if (count === 0) {
          checkDraw();
          return 1;
        }
        if (count > 0) {
          instanceBuffer ??= gl.createBuffer();
          if (!instanceBuffer)
            throw new Error("Instance buffer allocation failed");
          gl.bindBuffer(gl.ARRAY_BUFFER, instanceBuffer);
          if (instanceCapacity < count * 80) {
            instanceCapacity = Math.max(count * 80, instanceCapacity * 2, 1024);
            gl.bufferData(gl.ARRAY_BUFFER, instanceCapacity, gl.STREAM_DRAW);
          }
          gl.bufferSubData(
            gl.ARRAY_BUFFER,
            0,
            wholeFloats(pointer, count * 20),
            pointer / 4,
            count * 20,
          );
        }
        checkDraw();
        return 1;
      }),
    delete_mesh(handle: number): void {
      const mesh = meshes.get(handle >>> 0);
      invalidateSubmission();
      meshes.delete(handle >>> 0);
      if (mesh && !device.disposed && !gl.isContextLost()) deleteMesh(mesh);
    },

    create_mesh_uv: createMesh,
    draw_textured: drawMesh,
    reorder_mesh_indices: (
      handle: number,
      pointer: number,
      count: number,
    ): number =>
      status(() => {
        const mesh = meshes.get(handle >>> 0);
        if (!mesh || mesh.count !== count >>> 0)
          throw new Error("mesh index count changed");
        const indices = new Uint16Array(
          buffer(pointer >>> 0, (count >>> 0) * 2, 2),
          pointer >>> 0,
          count >>> 0,
        );
        bindVertexArray(mesh.vao);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, mesh.index);
        gl.bufferSubData(gl.ELEMENT_ARRAY_BUFFER, 0, indices);
        check();
        return 1;
      }),
  };
  return {
    imports,
    meshes,
    reset(lost: boolean) {
      if (!lost) {
        gl.deleteBuffer(instanceBuffer);
        for (const mesh of meshes.values()) deleteMesh(mesh);
      }
      instanceBuffer = null;
      instanceCount = 0;
      instanceCapacity = 0;
      meshes.clear();
    },
  };
}
