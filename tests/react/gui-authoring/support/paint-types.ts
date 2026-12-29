/** Captures stay in the page until the driver transfers the full RGBA bytes. */
export interface PaintImage {
  label: string;
  width: number;
  height: number;
  pixels: Uint8Array;
  sequence: bigint;
}
