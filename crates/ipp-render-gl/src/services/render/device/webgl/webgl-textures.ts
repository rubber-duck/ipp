import type { WebGlCommands } from "./webgl-types.js";

/** Uploaded bitmap textures share their handle space with atlas pages.
 * Only bitmaps have externally readable extents. */
export function createWebGlTextures(
  gl: WebGL2RenderingContext,
  device: WebGlCommands,
) {
  const { id, buffer, status, check } = device;
  const textures = new Map<number, WebGLTexture>();
  const textureExtents = new Map<number, readonly [number, number]>();

  const imports = {
    create_texture: (
      width: number,
      height: number,
      pointer: number,
      byteLength: number,
    ): number =>
      status(() => {
        width >>>= 0;
        height >>>= 0;
        byteLength >>>= 0;
        const expectedBytes = width * height * 4;
        if (
          !Number.isSafeInteger(expectedBytes) ||
          width === 0 ||
          height === 0 ||
          width > device.maxTextureSize ||
          height > device.maxTextureSize ||
          (byteLength !== 0 && expectedBytes !== byteLength)
        ) {
          throw new Error("Invalid texture size or MAX_TEXTURE_SIZE exceeded");
        }
        const pixels =
          byteLength === 0
            ? null
            : new Uint8Array(
                buffer(pointer >>> 0, byteLength),
                pointer >>> 0,
                byteLength,
              );
        const texture = gl.createTexture();
        if (!texture) throw new Error("WebGL texture allocation failed");
        let retained = false;
        try {
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, texture);
          gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, null);
          gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
          gl.pixelStorei(gl.UNPACK_ROW_LENGTH, 0);
          gl.pixelStorei(gl.UNPACK_SKIP_ROWS, 0);
          gl.pixelStorei(gl.UNPACK_SKIP_PIXELS, 0);
          gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
          gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
          gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.REPEAT);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_BASE_LEVEL, 0);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAX_LEVEL, 0);
          gl.texImage2D(
            gl.TEXTURE_2D,
            0,
            gl.SRGB8_ALPHA8,
            width,
            height,
            0,
            gl.RGBA,
            gl.UNSIGNED_BYTE,
            pixels,
          );
          check();
          const handle = id();
          textures.set(handle, texture);
          textureExtents.set(handle, [width, height]);
          retained = true;
          return handle;
        } finally {
          gl.bindTexture(gl.TEXTURE_2D, null);
          if (!retained) gl.deleteTexture(texture);
        }
      }),
    upload_texture_rows: (
      handle: number,
      width: number,
      firstRow: number,
      rows: number,
      pointer: number,
      byteLength: number,
    ): number =>
      status(() => {
        const texture = textures.get(handle >>> 0);
        width >>>= 0;
        firstRow >>>= 0;
        rows >>>= 0;
        byteLength >>>= 0;
        if (
          !texture ||
          width === 0 ||
          rows === 0 ||
          width > device.maxTextureSize ||
          firstRow + rows > device.maxTextureSize ||
          width * rows * 4 !== byteLength
        ) {
          throw new Error("Invalid texture upload rows or stale handle");
        }
        const pixels = new Uint8Array(
          buffer(pointer >>> 0, byteLength),
          pointer >>> 0,
          byteLength,
        );
        try {
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, texture);
          gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, null);
          gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
          gl.pixelStorei(gl.UNPACK_ROW_LENGTH, 0);
          gl.pixelStorei(gl.UNPACK_SKIP_ROWS, 0);
          gl.pixelStorei(gl.UNPACK_SKIP_PIXELS, 0);
          gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
          gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
          gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
          gl.texSubImage2D(
            gl.TEXTURE_2D,
            0,
            0,
            firstRow,
            width,
            rows,
            gl.RGBA,
            gl.UNSIGNED_BYTE,
            pixels,
          );
          check();
          return 1;
        } finally {
          gl.bindTexture(gl.TEXTURE_2D, null);
        }
      }),
    delete_texture: (handle: number): void => {
      const texture = textures.get(handle >>> 0);
      textures.delete(handle >>> 0);
      textureExtents.delete(handle >>> 0);
      if (texture && !device.disposed && !gl.isContextLost())
        gl.deleteTexture(texture);
    },
  };
  return {
    imports,
    textures,
    textureExtents,
    reset(lost: boolean) {
      if (!lost)
        for (const texture of textures.values()) gl.deleteTexture(texture);
      textures.clear();
      textureExtents.clear();
    },
  };
}
