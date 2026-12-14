// The phone's fingerprint must equal foto-core's (hash.rs); the Rust test
// quick_fingerprint_reference_value_shared_with_the_web_app checks the same value.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { quickFingerprint, quickRanges } from '../src/lib/fingerprint';

test('quick fingerprint matches the Rust reference value', async () => {
  const bytes = new Uint8Array(200_000).map((_, i) => (i * 7) % 251);
  assert.equal(await quickFingerprint(new Blob([bytes])), 'f25817aa166566f4b0fb7577ae2eefa52ceb392185721a146694cd23be237282');
});

test('quick ranges never overlap and cover small files once', () => {
  assert.deepEqual(quickRanges(10), [[0, 10], [10, 10]]);
  assert.deepEqual(quickRanges(65536 + 1), [[0, 65536], [65536, 65537]]);
  assert.deepEqual(quickRanges(200_000), [[0, 65536], [134464, 200000]]);
});
