// Signed stereo PCM wire. TRP2 (120 frames) remains the original profile.
// TRP3 is separately negotiated: 240 frames/16-bit or 160 frames/24-bit (984 bytes).
// Never accept a v3 frame on a v2 lane (or vice versa).
export const PCM_VERSION = 2;
export const PCM_LONG_VERSION = 3;
export const PCM_CHANNELS = 2;
export const PCM_FRAMES = 120;
export const PCM_SAMPLES = PCM_FRAMES * PCM_CHANNELS;
export const PCM_HEADER = 24;
export const PCM_MAX_BYTES = PCM_HEADER + PCM_SAMPLES * 3;
const MAGIC = 0x32505254; // TRP2, little endian
const LONG_MAGIC = 0x33505254; // TRP3, little endian
export const PCM_LONG_MAX_BYTES = 984;
const MAX_U32 = 0xffffffff;
const MAX_U64 = 0xffffffffffffffffn;
const validU32 = value => Number.isInteger(value) && value >= 0 && value <= MAX_U32;
const validU64 = value => typeof value === 'bigint' && value >= 0n && value <= MAX_U64;
export function isPCMFormat(f) {
  if (!f || (f.rate !== 44100 && f.rate !== 48000) || (f.bits !== 16 && f.bits !== 24)) return false;
  if (f.version === PCM_LONG_VERSION) return f.frames === (f.bits === 16 ? 240 : 160);
  return (f.version === undefined || f.version === PCM_VERSION) &&
    (f.frames === undefined || f.frames === PCM_FRAMES);
}
export function pcmWireVersion(f) {
  if (!isPCMFormat(f)) throw new RangeError('Unsupported PCM format');
  return f.version === PCM_LONG_VERSION ? PCM_LONG_VERSION : PCM_VERSION;
}
export function pcmFrames(f) {
  return pcmWireVersion(f) === PCM_LONG_VERSION ? f.frames : PCM_FRAMES;
}
export function pcmFormat(f) {
  return Object.freeze(pcmWireVersion(f)===PCM_LONG_VERSION ?
    {version:PCM_LONG_VERSION,rate:f.rate,bits:f.bits,frames:f.frames} : {rate:f.rate,bits:f.bits});
}
export function samePCMFormat(a, b) {
  return isPCMFormat(a) && isPCMFormat(b) && a.rate === b.rate && a.bits === b.bits &&
    pcmWireVersion(a) === pcmWireVersion(b) && pcmFrames(a) === pcmFrames(b);
}
export function packetBytes(f) {
  return PCM_HEADER + pcmFrames(f) * PCM_CHANNELS * f.bits / 8;
}
function bounds(f) {
  return f.bits === 16 ? [-32768, 32767] : [-8388608, 8388607];
}

// Pure selection helper: explicit opt-in and exact version/profile intersection.
// null means use existing Opus. Negotiating a format never starts a microphone,
// authorizes reverse capture or changes the live session; these are separate gates.
export function negotiatePCM(local, remote, preferred) {
  if (!isPCMFormat(preferred)) return null;
  const version=pcmWireVersion(preferred);
  const has = cap => cap?.pcmVersion === version && cap.enabled === true && Array.isArray(cap.formats) &&
    cap.formats.length <= 4 && cap.formats.every(f=>isPCMFormat(f)&&pcmWireVersion(f)===version);
  if (!has(local) || !has(remote)) return null;
  if (!local.formats.some(f => samePCMFormat(f, preferred)) ||
      !remote.formats.some(f => samePCMFormat(f, preferred))) return null;
  return pcmFormat(preferred);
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
      !(samples instanceof Int32Array) || samples.length !== pcmFrames(format)*PCM_CHANNELS) {
    throw new TypeError('Invalid PCM packet fields');
  }
  const [lo, hi] = bounds(format);
  if (samples.some(value => value < lo || value > hi)) throw new RangeError('PCM sample out of range');
  const buffer = new ArrayBuffer(packetBytes(format));
  const view = new DataView(buffer);
  view.setUint32(0, pcmWireVersion(format)===PCM_LONG_VERSION ? LONG_MAGIC : MAGIC, true);
  view.setUint32(4, sequence, true);
  view.setUint32(8, format.rate, true);
  view.setUint8(12, PCM_CHANNELS);
  view.setUint8(13, format.bits === 16 ? 2 : 3);
  view.setUint16(14, pcmFrames(format), true);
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
  if (view.getUint32(0, true) !== (pcmWireVersion(expected)===PCM_LONG_VERSION ? LONG_MAGIC : MAGIC) || view.getUint32(8, true) !== expected.rate ||
      view.getUint8(12) !== PCM_CHANNELS || view.getUint8(13) !== (expected.bits === 16 ? 2 : 3) ||
      view.getUint16(14, true) !== pcmFrames(expected)) return null;
  const sign = expected.bits === 16 ? 0x8000 : 0x800000;
  const samples = new Int32Array(pcmFrames(expected)*PCM_CHANNELS);
  let offset = PCM_HEADER;
  for (let i = 0; i < samples.length; i++) {
    let value = view.getUint8(offset++);
    value |= view.getUint8(offset++) << 8;
    if (expected.bits === 24) value |= view.getUint8(offset++) << 16;
    samples[i] = value >= sign ? value - sign * 2 : value;
  }
  return {
    format: pcmFormat(expected),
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
    this.format = pcmFormat(format);
    this.framesPerPacket=pcmFrames(format);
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
        packet.samples.length !== this.framesPerPacket*PCM_CHANNELS || packet.samples.some(value => value < lo || value > hi)) {
      this.dropped++;
      return false;
    }
    const seq = packet.sequence;
    if (this.next === null) {
      this.next = seq;
      this.nextFrame = packet.frameStart;
    }
    const distance = (seq - this.next) | 0;
    const expectedFrame = BigInt.asUintN(64, this.nextFrame + BigInt(distance) * BigInt(this.framesPerPacket));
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
    this.nextFrame = BigInt.asUintN(64, frameStart + BigInt(this.framesPerPacket));
    this.played = true;
    const packet = this.frames.get(sequence);
    this.frames.delete(sequence);
    if (!this.frames.size) this.started = false;
    if (packet) return {kind: 'packet', ...packet};
    this.underruns++;
    return {kind: 'gap', format: this.format, sequence, frameStart,
      samples: new Int32Array(this.framesPerPacket*PCM_CHANNELS)};
  }
}
