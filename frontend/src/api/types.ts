export type * from './gen';

/** Header of every binary message on /ws/cams (docs/CONTRACT.md §5). */
export const FRAME_VERSION = 1;
export const FRAME_HEADER_BYTES = 12;

export interface CamFrame {
  slot: number;
  /** Assignment generation of the slot; frames whose gen differs from the tile's are dropped. */
  gen: number;
  /** Per-slot monotonic counter; never draw a seq at or below the last drawn one. */
  seq: number;
  /** How old the frame was when the server sent it, in ms. */
  ageMs: number;
  jpeg: Blob;
}

/** Parses one binary /ws/cams message; returns null for anything malformed. */
export function parseCamFrame(data: ArrayBuffer): CamFrame | null {
  if (data.byteLength <= FRAME_HEADER_BYTES) return null;
  const head = new DataView(data, 0, FRAME_HEADER_BYTES);
  if (head.getUint8(0) !== FRAME_VERSION) return null;
  const slot = head.getUint8(1);
  if (slot < 1 || slot > 4) return null;
  return {
    slot,
    gen: head.getUint16(2),
    seq: head.getUint32(4),
    ageMs: head.getUint32(8),
    jpeg: new Blob([new Uint8Array(data, FRAME_HEADER_BYTES)], { type: 'image/jpeg' }),
  };
}
