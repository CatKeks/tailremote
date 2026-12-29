// Experimental native PCM browser playout. No media device is opened here;
// an authorized, negotiated session owner must load and connect this worklet.
// Render rate must equal wire rate until a validated drift/resampler exists.
import {PCM_FRAMES, PCM_SAMPLES, isPCMFormat, samePCMFormat} from './pcm-audio-wire.js';

const U32 = 0xffffffff;
const U64 = 0xffffffffffffffffn;
const validSeq = x => Number.isInteger(x) && x >= 0 && x <= U32;
const validFrame = x => typeof x === 'bigint' && x >= 0n && x <= U64;

export class StudioPCMPlayout {
  constructor({format, renderRate, authorized = false, target = 8, capacity = 32} = {}) {
    if (!isPCMFormat(format) || renderRate !== format.rate ||
        !Number.isInteger(capacity) || capacity < 1 || capacity > 64 ||
        (capacity & (capacity - 1)) ||
        !Number.isInteger(target) || target < 1 || target > capacity)
      throw new RangeError('Invalid Studio playout profile or mismatched render sample rate');
    this.format = Object.freeze({rate: format.rate, bits: format.bits});
    this.target = target;
    this.capacity = capacity;
    this.scale = format.bits === 16 ? 32768 : 8388608;
    this.active = authorized === true;
    this.muted = false;
    this.slots = Array.from({length:capacity}, () => new Int32Array(PCM_SAMPLES));
    this.occupied = new Uint8Array(capacity);
    this.sequences = new Uint32Array(capacity);
    this.current = new Int32Array(PCM_SAMPLES);
    this.stats = {accepted:0, dropped:0, gaps:0, bufferedSilenceFrames:0, mediaFrames:0};
    this.reset();
  }

  // Only authenticated session owner may invoke reset across stream epochs.
  // Never reset automatically on a malformed/out-of-window packet.
  reset() {
    this.occupied.fill(0);
    this.current.fill(0);
    this.next = null;
    this.nextFrameLo = 0;
    this.nextFrameHi = 0;
    this.count = 0;
    this.offset = PCM_FRAMES;
    this.currentGap = false;
    this.started = false;
    this.played = false;
  }

  stop() {
    this.active = false;
    this.reset();
  }

  setMuted(muted) {
    if (typeof muted === 'boolean') this.muted = muted;
  }

  push(packet) {
    if (!this.active || !packet || !samePCMFormat(this.format, packet.format) ||
        !validSeq(packet.sequence) || !validFrame(packet.frameStart) ||
        !(packet.samples instanceof Int32Array) || packet.samples.length !== PCM_SAMPLES) {
      this.stats.dropped++;
      return false;
    }
    for (const v of packet.samples) {
      if (v < -this.scale || v >= this.scale) {
        this.stats.dropped++;
        return false;
      }
    }
    const seq = packet.sequence;
    const frame = packet.frameStart;
    const anchor = this.next === null ? seq : this.next;
    const anchorFrame = this.next === null ? frame : (BigInt(this.nextFrameHi) << 32n) | BigInt(this.nextFrameLo);
    const distance = (seq - anchor) | 0;
    const expected = BigInt.asUintN(64, anchorFrame + BigInt(distance) * BigInt(PCM_FRAMES));
    const slot = seq & (this.capacity - 1);
    if (frame !== expected || this.occupied[slot] || distance >= this.capacity ||
        (distance < 0 && (this.started || this.played || distance <= -this.capacity))) {
      this.stats.dropped++;
      return false;
    }
    if (distance < 0) {
      for (let i = 0; i < this.capacity; i++) {
        if (this.occupied[i] && ((this.sequences[i] - seq) >>> 0) >= this.capacity) {
          this.stats.dropped++;
          return false;
        }
      }
    }
    if (this.next === null || distance < 0) {
      this.next = seq;
      this.nextFrameLo = Number(frame & 0xffffffffn);
      this.nextFrameHi = Number(frame >> 32n);
    }
    this.slots[slot].set(packet.samples);
    this.sequences[slot] = seq;
    this.occupied[slot] = 1;
    this.count++;
    this.stats.accepted++;
    if (this.count >= this.target) this.started = true;
    return true;
  }

  // No per-render packet/silence arrays. The current packet is copied into a
  // preallocated slot and can span any render quantum; slot reuse cannot
  // overwrite the samples already selected for rendering.
  selectNext() {
    if (!this.started || this.next === null) return false;
    const seq = this.next;
    const slot = seq & (this.capacity - 1);
    this.next = (seq + 1) >>> 0;
    const oldLo = this.nextFrameLo;
    this.nextFrameLo = (oldLo + PCM_FRAMES) >>> 0;
    if (this.nextFrameLo < oldLo) this.nextFrameHi = (this.nextFrameHi + 1) >>> 0;
    this.played = true;
    this.offset = 0;
    if (this.occupied[slot] && this.sequences[slot] === seq) {
      this.current.set(this.slots[slot]);
      this.occupied[slot] = 0;
      this.count--;
      this.currentGap = false;
    } else {
      this.currentGap = true;
      this.stats.gaps++;
    }
    if (this.count === 0) this.started = false;
    return true;
  }

  render(left, right) {
    if (!(left instanceof Float32Array) || !(right instanceof Float32Array) || left.length !== right.length)
      throw new TypeError('Studio PCM output must be stereo Float32 channels');
    if (!this.active) {
      left.fill(0); right.fill(0);
      return;
    }
    let written = 0;
    while (written < left.length) {
      if (this.offset >= PCM_FRAMES && !this.selectNext()) {
        left.fill(0, written); right.fill(0, written);
        this.stats.bufferedSilenceFrames += left.length - written;
        break;
      }
      const take = Math.min(PCM_FRAMES - this.offset, left.length - written);
      if (this.muted || this.currentGap) {
        left.fill(0, written, written + take);
        right.fill(0, written, written + take);
      } else {
        for (let i = 0; i < take; i++) {
          const at = (this.offset + i) * 2;
          left[written + i] = this.current[at] / this.scale;
          right[written + i] = this.current[at + 1] / this.scale;
        }
      }
      written += take;
      this.offset += take;
      this.stats.mediaFrames += take;
    }
  }
}

// The production viewer does not import or connect this node yet. Explicit
// owner authorization, exact AudioContext sample rate and stereo output only.
// The initial bounded packet list permits a deliberate prebuffer hand-off.
if (typeof registerProcessor === 'function' && typeof AudioWorkletProcessor === 'function') {
  class StudioPCMWorklet extends AudioWorkletProcessor {
    constructor(options) {
      super();
      const config = options.processorOptions ?? {};
      this.playout = new StudioPCMPlayout({...config, renderRate: sampleRate});
      if (Array.isArray(config.initialPackets) && config.initialPackets.length <= this.playout.capacity) {
        for (const p of config.initialPackets) this.playout.push(p);
      }
      this.primedSent = false;
      this.port.onmessage = ({data}) => {
        if (data?.type === 'packet') {
          if (this.playout.push(data.packet) && this.playout.started && !this.primedSent) {
            this.primedSent = true;
            this.port.postMessage({type:'primed'});
          }
        } else if (data?.type === 'mute') this.playout.setMuted(data.muted);
        else if (data?.type === 'reset') { this.playout.reset(); this.primedSent = false; }
        else if (data?.type === 'stop') this.playout.stop();
        else if (data?.type === 'stats') this.port.postMessage({type:'stats', stats:{...this.playout.stats}});
      };
    }
    process(_inputs, outputs) {
      const channels = outputs[0];
      if (channels?.length === 2 && channels[0].length === channels[1].length) {
        this.playout.render(channels[0], channels[1]);
      } else if (channels) {
        for (const ch of channels) ch.fill(0);
      }
      return true;
    }
  }
  registerProcessor('studio-pcm-playout', StudioPCMWorklet);
}
