import jsQR from 'jsqr';

/** The text of the QR code in a frame. Printed codes are dark on white, so the inverted try is left out. */
export function decodeFrame(rgba: Uint8ClampedArray, width: number, height: number): string | null {
  return jsQR(rgba, width, height, { inversionAttempts: 'dontInvert' })?.data ?? null;
}
