// Experimental signed integer stereo PCM codec. No live session integration.
export const PCM_VERSION = 2;
export const PCM_CHANNELS = 2;
export const PCM_FRAMES = 120;
export const PCM_SAMPLES = PCM_FRAMES * PCM_CHANNELS;
export const PCM_HEADER = 24;
export const PCM_MAX_BYTES = PCM_HEADER + PCM_SAMPLES * 3;
const MAGIC = 0x32505254; // TRP2, little endian
const MAX_U32 = 0xffffffff;
const MAX_U64 = 0xffffffffffffffffn;
const validU32 = value => Number.isInteger(value) && value >= 0 && value <= MAX_U32;
const validU64 = value => typeof value === 'bigint' && value >= 0n && value <= MAX_U64;
export function isPCMFormat(f) {
  return !!f && (f.rate === 44100 || f.rate === 48000) && (f.bits === 16 || f.bits === 24);
}
export function samePCMFormat(a, b) {
  return isPCMFormat(a) && isPCMFormat(b) && a.rate === b.rate && a.bits === b.bits;
}
export function packetBytes(f) {
  if (!isPCMFormat(f)) throw new RangeError('Unsupported PCM format');
  return PCM_HEADER + PCM_SAMPLES * f.bits / 8;
}
function bounds(f) {
  return f.bits === 16 ? [-32768, 32767] : [-8388608, 8388607];
}

// Pure selection helper: explicit opt-in and exact version/profile intersection.
// null means use existing Opus. Negotiating a format never starts a microphone,
// authorizes reverse capture or changes the live session; these are separate gates.
export function negotiatePCM(local, remote, preferred) {
  const has = cap => Number.isInteger(cap?.pcmVersion) &&
    cap.pcmVersion === PCM_VERSION && cap.enabled === true && Array.isArray(cap.formats) &&
    cap.formats.length <= 4 && cap.formats.every(isPCMFormat);
  if (!has(local) || !has(remote) || !isPCMFormat(preferred)) return null;
  if (!local.formats.some(f => samePCMFormat(f, preferred)) ||
      !remote.formats.some(f => samePCMFormat(f, preferred))) return null;
  return Object.freeze({rate: preferred.rate, bits: preferred.bits});
}

// Same quantization as native code. Conversion is explicit and separate from wire.
export function quantizePCM(value, format) {
  if (!isPCMFormat(format) || !Number.isFinite(value)) throw new RangeError('Invalid sample or PCM format');
  const [lo, hi] = bounds(format);
  if (value <= -1) return lo;
  if (value >= 1) return hi;
  const scaled = value * -lo;
  const rounded = Math.trunc(scaled + (scaled < 0 ? -0.5 : 0.5));
  return Math.max(lo, Math.min(hi, rounded)) || 0;
}

export function encodePCM({format, sequence, frameStart, samples}) {
  if (!isPCMFormat(format) || !validU32(sequence) || !validU64(frameStart) ||
      !(samples instanceof Int32Array) || samples.length !== PCM_SAMPLES) {
    throw new TypeError('Invalid PCM packet fields');
  }
  const [lo, hi] = bounds(format);
  if (samples.some(value => value < lo || value > hi)) throw new RangeError('PCM sample out of range');
  const buffer = new ArrayBuffer(packetBytes(format));
  const view = new DataView(buffer);
  view.setUint32(0, MAGIC, true);
  view.setUint32(4, sequence, true);
  view.setUint32(8, format.rate, true);
  view.setUint8(12, PCM_CHANNELS);
  view.setUint8(13, format.bits === 16 ? 2 : 3);
  view.setUint16(14, PCM_FRAMES, true);
  view.setBigUint64(16, frameStart, true);
  let offset = PCM_HEADER;
  for (const value of samples) {
    view.setUint8(offset++, value & 0xff);
    view.setUint8(offset++, (value >>> 8) & 0xff);
    if (format.bits === 24) view.setUint8(offset++, (value >>> 16) & 0xff);
  }
  return buffer;
}

export function decodePCM(buffer, expected) {
  if (!isPCMFormat(expected) || !(buffer instanceof ArrayBuffer) ||
      buffer.byteLength !== packetBytes(expected)) return null;
  const view = new DataView(buffer);
  if (view.getUint32(0, true) !== MAGIC || view.getUint32(8, true) !== expected.rate ||
      view.getUint8(12) !== PCM_CHANNELS || view.getUint8(13) !== (expected.bits === 16 ? 2 : 3) ||
      view.getUint16(14, true) !== PCM_FRAMES) return null;
  const sign = expected.bits === 16 ? 0x8000 : 0x800000;
  const samples = new Int32Array(PCM_SAMPLES);
  let offset = PCM_HEADER;
  for (let i = 0; i < PCM_SAMPLES; i++) {
    let value = view.getUint8(offset++);
    value |= view.getUint8(offset++) << 8;
    if (expected.bits === 24) value |= view.getUint8(offset++) << 16;
    samples[i] = value >= sign ? value - sign * 2 : value;
  }
  return {
    format: {rate: expected.rate, bits: expected.bits},
    sequence: view.getUint32(4, true),
    frameStart: view.getBigUint64(16, true),
    samples,
  };
}

// Fixed-frame reordering queue for a single negotiated stream epoch. Not a
// clock controller. A gap advances media time, an underrun re-buffers without
// admitting old packets, and large discontinuities require explicit reset by
// the authenticated session owner. No untrusted packet can enlarge the window.
export class PCMQueue {
  constructor({format, target = 8, capacity = 40}) {
    if (!isPCMFormat(format) || !Number.isInteger(target) || !Number.isInteger(capacity) ||
        target < 1 || capacity < target || capacity > 256) throw new RangeError('Invalid queue profile');
    this.format = Object.freeze({rate: format.rate, bits: format.bits});
    this.target = target;
    this.capacity = capacity;
    this.dropped = 0;
    this.underruns = 0;
    this.reset();
  }
  reset() {
    this.frames = new Map();
    this.next = null;
    this.nextFrame = null;
    this.started = false;
    this.played = false;
  }
  push(packet) {
    const [lo, hi] = bounds(this.format);
    if (!packet || !samePCMFormat(this.format, packet.format) || !validU32(packet.sequence) ||
        !validU64(packet.frameStart) || !(packet.samples instanceof Int32Array) ||
        packet.samples.length !== PCM_SAMPLES || packet.samples.some(value => value < lo || value > hi)) {
      this.dropped++;
      return false;
    }
    const seq = packet.sequence;
    if (this.next === null) {
      this.next = seq;
      this.nextFrame = packet.frameStart;
    }
    const distance = (seq - this.next) | 0;
    const expectedFrame = BigInt.asUintN(64, this.nextFrame + BigInt(distance) * BigInt(PCM_FRAMES));
    if (packet.frameStart !== expectedFrame || this.frames.has(seq) || distance >= this.capacity ||
        (distance < 0 && (this.started || this.played || distance <= -this.capacity))) {
      this.dropped++;
      return false;
    }
    if (distance < 0) {
      // Move the initial anchor back only if every already queued packet still
      // fits in the declared capacity. Never rewind after playout begins.
      for (const queued of this.frames.keys()) {
        if (((queued - seq) >>> 0) >= this.capacity) {
          this.dropped++;
          return false;
        }
      }
      this.next = seq;
      this.nextFrame = packet.frameStart;
    }
    this.frames.set(seq, {
      format: this.format, sequence: seq, frameStart: packet.frameStart,
      samples: packet.samples.slice(),
    });
    if (this.frames.size >= this.target) this.started = true;
    return true;
  }
  pull() {
    if (!this.started) return {kind: 'buffering'};
    const sequence = this.next;
    const frameStart = this.nextFrame;
    this.next = (sequence + 1) >>> 0;
    this.nextFrame = BigInt.asUintN(64, frameStart + BigInt(PCM_FRAMES));
    this.played = true;
    const packet = this.frames.get(sequence);
    this.frames.delete(sequence);
    if (!this.frames.size) this.started = false;
    if (packet) return {kind: 'packet', ...packet};
    this.underruns++;
    return {kind: 'gap', format: this.format, sequence, frameStart,
      samples: new Int32Array(PCM_SAMPLES)};
  }
}
