/** Per-context operations shared by WebGL import groups. Limits and disposal
 * remain live across context restoration and release. */
export interface WebGlCommands {
  readonly disposed: boolean;
  readonly maxTextureSize: number;
  id(): number;
  status(operation: () => number): number;
  check(): void;
  checkDraw(): void;
  buffer(pointer: number, bytes: number, alignment?: number): ArrayBuffer;
  floats(pointer: number, count: number): Float32Array<ArrayBuffer>;
  wholeFloats(pointer: number, count: number): Float32Array<ArrayBuffer>;
  useProgram(program: WebGLProgram | null): void;
  bindVertexArray(vao: WebGLVertexArrayObject | null): void;
  invalidateSubmission(): void;
}
