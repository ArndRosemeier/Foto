// Hashes the phone computes before and while sending. They must match
// foto-core's `hash.rs`: BLAKE3, and for the quick fingerprint the first and
// last 64 KiB (see QUICK_SPAN there).
//
// hash-wasm runs as WebAssembly, so it works on plain http:// LAN pages,
// where the browser's crypto.subtle is not available.
import { createBLAKE3, blake3 } from 'hash-wasm';

export const QUICK_SPAN = 64 * 1024;

export interface Blobish {
  size: number;
  slice(start: number, end: number): { arrayBuffer(): Promise<ArrayBuffer> };
}

export function quickRanges(size: number): [[number, number], [number, number]] {
  const headEnd = Math.min(size, QUICK_SPAN);
  const tailStart = Math.max(headEnd, size - QUICK_SPAN);
  return [[0, headEnd], [tailStart, size]];
}

export async function quickFingerprint(file: Blobish): Promise<string> {
  const [[h0, h1], [t0, t1]] = quickRanges(file.size);
  const h = await createBLAKE3();
  h.init();
  h.update(new Uint8Array(await file.slice(h0, h1).arrayBuffer()));
  if (t1 > t0) h.update(new Uint8Array(await file.slice(t0, t1).arrayBuffer()));
  return h.digest('hex');
}

export async function hashChunk(bytes: Uint8Array): Promise<string> {
  return blake3(bytes);
}

export { createBLAKE3 };
