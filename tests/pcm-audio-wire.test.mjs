import test from 'node:test';
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {
  PCM_VERSION, PCM_FRAMES, PCM_HEADER, PCM_SAMPLES, PCM_MAX_BYTES,
  packetBytes, encodePCM, decodePCM, quantizePCM, negotiatePCM, PCMQueue,
} from '../web/pcm-audio-wire.js';

const formats = [44100, 48000].flatMap(rate => [16, 24].map(bits => ({rate, bits})));
const min = format => -(2 ** (format.bits - 1));
const max = format => -min(format) - 1;
const position = {sequence: 0xffffffff, frameStart: 0xfedcba9876543210n};
function fixture(format, pos = position) {
  const lo = min(format), hi = max(format);
  return {format, ...pos, samples: Int32Array.from({length: PCM_SAMPLES}, (_, i) =>
    [lo, hi, -1, 0, 1, lo + i, hi - i, -i * 17][i % 8])};
}
const bytes = arrayBuffer => new Uint8Array(arrayBuffer);
const roundtrip = p => decodePCM(encodePCM(p), p.format);

for (const format of formats) {
  test(`signed PCM ${format.rate}/${format.bits} wire exactness, bounds and endian`, () => {
    const p = fixture(format);
    const encoded = encodePCM(p);
    assert.equal(encoded.byteLength, format.bits === 16 ? 504 : 744);
    assert.ok(encoded.byteLength <= PCM_MAX_BYTES);
    const data = bytes(encoded);
    assert.equal(Buffer.from(data.slice(0, 4)).toString('ascii'), 'TRP2');
    assert.deepEqual([...data.slice(16, 24)], [0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe]);
    assert.deepEqual([...data.slice(PCM_HEADER, PCM_HEADER + format.bits / 8)],
      format.bits === 16 ? [0, 0x80] : [0, 0, 0x80]);
    assert.deepEqual(roundtrip(p), p);
    assert.equal(decodePCM(encoded.slice(0, -1), format), null);
    assert.equal(decodePCM(new ArrayBuffer(encoded.byteLength + 1), format), null);
    assert.equal(decodePCM(encoded, {rate: format.rate === 44100 ? 48000 : 44100, bits: format.bits}), null);
    assert.equal(decodePCM(encoded, {rate: format.rate, bits: format.bits === 16 ? 24 : 16}), null);
    for (const [offset, value] of [[3, 0x31], [12, 1], [13, 1], [14, 121], [15, 1]]) {
      const copy = encoded.slice(0);
      bytes(copy)[offset] = value;
      assert.equal(decodePCM(copy, format), null);
    }
    p.samples[0] = min(format) - 1;
    assert.throws(() => encodePCM(p), RangeError);
    p.samples[0] = max(format) + 1;
    assert.throws(() => encodePCM(p), RangeError);
    assert.throws(() => encodePCM({...fixture(format), frameStart: -1n}), TypeError);
    assert.throws(() => encodePCM({...fixture(format), frameStart: Number.MAX_SAFE_INTEGER}), TypeError);
    assert.throws(() => encodePCM({...fixture(format), sequence: 0x100000000}), TypeError);
  });
  test(`signed PCM ${format.rate}/${format.bits} deterministic clipping and rounding`, () => {
    assert.equal(quantizePCM(-1.5, format), min(format));
    assert.equal(quantizePCM(1.5, format), max(format));
    const halfLSB = -0.5 / min(format);
    assert.equal(quantizePCM(halfLSB, format), 1);
    assert.equal(quantizePCM(-halfLSB, format), -1);
    assert.equal(quantizePCM(0, format), 0);
    assert.throws(() => quantizePCM(NaN, format), RangeError);
    assert.throws(() => quantizePCM(Infinity, format), RangeError);
  });
}

test('explicit capability/version intersection, no silent renegotiation', () => {
  const preference = {rate: 48000, bits: 24};
  const local = {enabled: true, pcmVersion: PCM_VERSION, formats};
  assert.deepEqual(negotiatePCM(local, local, preference), preference);
  assert.equal(negotiatePCM(local, null, preference), null);
  assert.equal(negotiatePCM(local, {...local, enabled: false}, preference), null);
  assert.equal(negotiatePCM(local, {...local, pcmVersion: 1}, preference), null);
  assert.equal(negotiatePCM(local, {...local, formats: [formats[0]]}, preference), null);
  assert.equal(negotiatePCM(local, {...local, formats: [...formats, preference]}, preference), null);
  assert.equal(negotiatePCM(local, local, {rate: 96000, bits: 32}), null);
  assert.throws(() => packetBytes({rate: 96000, bits: 32}));
});

test('reorders within window, handles sequence and sample-time wrap, rejects stale/duplicates', () => {
  const format = formats[3];
  const q = new PCMQueue({format, target: 3, capacity: 5});
  const start = 0xffffffffffffff00n;
  const wrapFrame = n => BigInt.asUintN(64, start + BigInt(n * PCM_FRAMES));
  const packet = n => fixture(format, {sequence: (0xfffffffe + n) >>> 0, frameStart: wrapFrame(n)});
  assert.equal(q.push(packet(1)), true);
  assert.equal(q.push(packet(0)), true);
  assert.equal(q.push(packet(2)), true);
  assert.equal(q.push(packet(1)), false);
  assert.equal(q.push({...packet(3), frameStart: 0n}), false);
  assert.deepEqual(q.pull(), {kind: 'packet', ...packet(0)});
  assert.deepEqual(q.pull(), {kind: 'packet', ...packet(1)});
  assert.deepEqual(q.pull(), {kind: 'packet', ...packet(2)});
  assert.equal(q.pull().kind, 'buffering');
  assert.equal(q.push(packet(1)), false);
  assert.equal(q.push(packet(4)), true);
  assert.equal(q.push(packet(5)), true);
  assert.equal(q.push(packet(6)), true);
  const gap = q.pull();
  assert.equal(gap.kind, 'gap');
  assert.equal(gap.sequence, packet(3).sequence);
  assert.equal(gap.frameStart, packet(3).frameStart);
  assert.ok(gap.samples.every(x => x === 0));
  assert.equal(q.push(packet(3)), false);
  assert.deepEqual(q.pull(), {kind: 'packet', ...packet(4)});
});

test('bounded initial reorder and explicit session reset', () => {
  const format = formats[0];
  const q = new PCMQueue({format, target: 4, capacity: 4});
  const packet = n => fixture(format, {sequence: n, frameStart: BigInt(n * PCM_FRAMES)});
  assert.equal(q.push(packet(3)), true);
  assert.equal(q.push(packet(6)), true);
  assert.equal(q.push(packet(2)), false); // moving anchor back would exceed window
  assert.equal(q.push(packet(1000)), false);
  assert.equal(q.push({...packet(4), format: formats[1]}), false);
  assert.equal(q.frames.size, 2);
  assert.equal(q.pull().kind, 'buffering');
  assert.equal(q.push(packet(4)), true);
  const p = packet(5);
  assert.equal(q.push(p), true);
  p.samples.fill(0);
  assert.equal(q.pull().sequence, 3);
  assert.equal(q.pull().sequence, 4);
  assert.deepEqual(q.pull().samples, packet(5).samples);
  q.reset();
  assert.equal(q.push(packet(1000)), true);
  assert.equal(q.pull().kind, 'buffering');
});

test('native C codec bidirectional interoperability at every profile', {
  skip: process.env.STUDIO_PCM_NATIVE_FIXTURE ? false : 'Compile tests/media/pcm/pcm_wire.c and set STUDIO_PCM_NATIVE_FIXTURE',
}, () => {
  const binary = process.env.STUDIO_PCM_NATIVE_FIXTURE;
  const invoke = (args, options = {}) => {
    const result = spawnSync(binary, args, options);
    assert.equal(result.error, undefined, result.error?.message);
    assert.equal(result.status, 0, String(result.stderr));
    return result.stdout;
  };
  invoke([]);
  for (const format of formats) {
    const p = fixture(format);
    const native = invoke(['emit', String(format.rate), String(format.bits)]);
    const js = Buffer.from(encodePCM(p));
    assert.deepEqual(native, js);
    assert.deepEqual(decodePCM(Uint8Array.from(native).buffer, format), p);
    invoke(['check', String(format.rate), String(format.bits)], {input: js});
  }
});
