// Experimental native PCM browser playout. No media device is opened here;
// an authorized, negotiated session owner must load and connect this worklet.
// Render rate must equal wire rate until a validated drift/resampler exists.
import {PCM_CHANNELS, PCM_FRAMES, isPCMFormat, samePCMFormat, pcmFormat, pcmFrames} from './pcm-audio-wire.js';

const U32 = 0xffffffff;
const U64 = 0xffffffffffffffffn;
const validSeq = x => Number.isInteger(x) && x >= 0 && x <= U32;
const validFrame = x => typeof x === 'bigint' && x >= 0n && x <= U64;

export class StudioPCMPlayout {
  constructor({format, renderRate, authorized = false, target = 8, capacity = 32, maxTarget = target, adaptiveStep = 4, concealment = 'strict'} = {}) {
    if (!['strict','comfort'].includes(concealment) || !isPCMFormat(format) || renderRate !== format.rate ||
        !Number.isInteger(capacity) || capacity < 1 || capacity > 128 ||
        (capacity & (capacity - 1)) ||
        !Number.isInteger(target) || target < 1 || target > capacity ||
        !Number.isInteger(maxTarget) || maxTarget < target || maxTarget > capacity ||
        !Number.isInteger(adaptiveStep) || adaptiveStep < 1 || adaptiveStep > 8)
      throw new RangeError('Invalid Studio playout profile or mismatched render sample rate');
    this.format = pcmFormat(format);
    this.framesPerPacket=pcmFrames(format);
    this.samplesPerPacket=this.framesPerPacket*PCM_CHANNELS;
    this.target = target;
    this.targetFloor = target;
    this.maxTarget = maxTarget;
    this.adaptiveStep = adaptiveStep;
    this.capacity = capacity;
    this.scale = format.bits === 16 ? 32768 : 8388608;
    this.comfort = concealment === 'comfort';
    // Missing-media-only short ramps, no added render delay; received samples remain exact.
    this.rampFrames=Math.min(Math.round(renderRate*0.0007),Math.floor(this.framesPerPacket/2));
    this.active = authorized === true;
    this.muted = false;
    this.slots = Array.from({length:capacity}, () => new Int32Array(this.samplesPerPacket));
    this.occupied = new Uint8Array(capacity);
    this.sequences = new Uint32Array(capacity);
    this.current = new Int32Array(this.samplesPerPacket);
    this.stats = {accepted:0, dropped:0, invalidDrops:0, lateDrops:0, duplicateDrops:0, farDrops:0,
      gaps:0, bufferedSilenceFrames:0, mediaFrames:0, playedPacketFrames:0, nonzeroRenderedFrames:0,
      underruns:0, reanchors:0, skippedPackets:0, recoveryCandidates:0, discardedOnReanchor:0, highWater:0,
      targetIncreases:0, preStartSilenceFrames:0, postStartSilenceFrames:0, renderClockFrames:0,
      maxArrivalGapFrames:0, maxArrivalBurstPackets:0, concealedGapFrames:0, concealedUnderrunFrames:0};
    // A small fixed candidate window is used ONLY after real rendered underrun.
    // It never enlarges the main queue or permits a single packet to rebase.
    this.recoveryCapacity=Math.min(capacity,8);
    this.recoveryConfirm=3;
    this.recoverySlots=Array.from({length:this.recoveryCapacity},()=>new Int32Array(this.samplesPerPacket));
    this.recoveryUsed=new Uint8Array(this.recoveryCapacity);
    this.recoverySeqs=new Uint32Array(this.recoveryCapacity);
    this.meterPeak=this.meterEnergy=this.meterSamples=0;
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
    this.offset = this.framesPerPacket;
    this.currentGap = false;
    this.started = false;
    this.played = false;
    this.underrunFrames=0;
    this.recoveryAnchor=null;
    this.recoveryCount=0;
    this.recoveryUsed.fill(0);
    this.target=this.targetFloor;
    this.lastArrivalFrame=null;
    this.arrivalBurst=0;
    this.lastL=this.lastR=this.gapFromL=this.gapFromR=this.gapToL=this.gapToR=this.underFromL=this.underFromR=0;
    this.underrunRampOffset=0;
  }

  stop() {
    this.active = false;
    this.reset();
  }

  setMuted(muted) {
    if (typeof muted === 'boolean') {
      this.muted = muted;
      if(muted)this.lastL=this.lastR=this.gapFromL=this.gapFromR=this.gapToL=this.gapToR=this.underFromL=this.underFromR=0;
    }
  }

  setConcealment(mode) {
    if(!this.active||!['strict','comfort'].includes(mode))return false;
    const comfort=mode==='comfort';
    if(this.comfort===comfort)return true;
    this.comfort=comfort;
    // Do not resurrect a synthetic edge selected under a prior mode.
    this.gapFromL=this.gapFromR=this.gapToL=this.gapToR=this.underFromL=this.underFromR=0;
    this.underrunRampOffset=this.rampFrames;
    if(this.currentGap||this.underrunFrames>0)this.lastL=this.lastR=0;
    return true;
  }

  drop(kind) { this.stats.dropped++; this.stats[kind]++; return false; }
  clearRecovery(countDrops=true) {
    if(countDrops){this.stats.dropped+=this.recoveryCount;this.stats.farDrops+=this.recoveryCount;}
    this.recoveryUsed.fill(0);
    this.recoveryCount=0;
    this.recoveryAnchor=null;
  }

  // Re-anchor only forward, after the renderer has genuinely exhausted media
  // and at least a prebuffer's worth of silence has elapsed. Confirm with a
  // consecutive run of independently validated future sequence/frame packets.
  // A stale/malformed/single far packet cannot move the playhead. Allow a
  // forward jump bounded by elapsed render silence plus two fixed windows.
  tryRecovery(packet, distance) {
    if(this.recoveryCapacity<this.recoveryConfirm || !this.played || this.started || this.offset<this.framesPerPacket ||
       this.underrunFrames<this.targetFloor*this.framesPerPacket ||
       distance>Math.floor(this.underrunFrames/this.framesPerPacket)+2*this.capacity)
      return this.drop('farDrops');
    const seq=packet.sequence, n=this.recoveryCapacity;
    if(this.recoveryAnchor===null)this.recoveryAnchor=seq;
    let relative=(seq-this.recoveryAnchor)|0;
    if(relative<0) {
      // Permit initial out-of-order arrival without changing existing slots.
      let fits=relative>-n;
      if(fits)for(let i=0;i<n;i++)
        if(this.recoveryUsed[i]&&((this.recoverySeqs[i]-seq)>>>0)>=n){fits=false;break;}
      if(!fits)this.clearRecovery();
      this.recoveryAnchor=seq;
    } else if(relative>=n) {
      // Old pending candidates are not playback. A new small window may
      // collect evidence, but does not advance the real playhead yet.
      this.clearRecovery();
      this.recoveryAnchor=seq;
    }
    const slot=seq&(n-1);
    if(this.recoveryUsed[slot])return this.drop('duplicateDrops');
    this.recoverySlots[slot].set(packet.samples);
    this.recoverySeqs[slot]=seq;this.recoveryUsed[slot]=1;
    this.recoveryCount++;this.stats.recoveryCandidates++;
    let confirmed=null;
    for(let i=0;i<=n-this.recoveryConfirm;i++) {
      const first=(this.recoveryAnchor+i)>>>0;
      let complete=true;
      for(let j=0;j<this.recoveryConfirm;j++){
        const expected=(first+j)>>>0, at=expected&(n-1);
        if(!this.recoveryUsed[at]||this.recoverySeqs[at]!==expected){complete=false;break;}
      }
      if(complete){confirmed=first;break;}
    }
    if(confirmed===null)return false; // Pending evidence; not an accepted media packet.
    const advance=(confirmed-this.next)|0;
    if(advance<this.capacity)return false;
    const frame=BigInt.asUintN(64,((BigInt(this.nextFrameHi)<<32n)|BigInt(this.nextFrameLo))+
      BigInt(advance)*BigInt(this.framesPerPacket));
    // Discard any obsolete partially refilled original queue only once a
    // discontinuity is confirmed. Never replay the old packet or reset the
    // authorization epoch. Candidate memory stays strictly bounded.
    this.stats.discardedOnReanchor+=this.count;
    this.occupied.fill(0);this.count=0;
    this.next=confirmed;
    this.nextFrameLo=Number(frame&0xffffffffn);this.nextFrameHi=Number(frame>>32n);
    this.stats.reanchors++;this.stats.skippedPackets+=advance;
    for(let i=0;i<n;i++){
      if(!this.recoveryUsed[i])continue;
      const candidate=this.recoverySeqs[i],delta=(candidate-confirmed)|0;
      if(delta<0||delta>=this.capacity){this.drop('farDrops');continue;}
      const at=candidate&(this.capacity-1);
      this.slots[at].set(this.recoverySlots[i]);
      this.sequences[at]=candidate;this.occupied[at]=1;this.count++;this.stats.accepted++;
    }
    this.clearRecovery(false);
    this.stats.highWater=Math.max(this.stats.highWater,this.count);
    this.started=this.count>=this.target;
    this.underrunFrames=0;
    return true;
  }

  push(packet) {
    if (!this.active || !packet || !samePCMFormat(this.format, packet.format) ||
        !validSeq(packet.sequence) || !validFrame(packet.frameStart) ||
        !(packet.samples instanceof Int32Array) || packet.samples.length !== this.samplesPerPacket) {
      return this.drop('invalidDrops');
    }
    for (const v of packet.samples) {
      if (v < -this.scale || v >= this.scale) return this.drop('invalidDrops');
    }
    const seq = packet.sequence;
    const frame = packet.frameStart;
    const anchor = this.next === null ? seq : this.next;
    const anchorFrame = this.next === null ? frame : (BigInt(this.nextFrameHi) << 32n) | BigInt(this.nextFrameLo);
    const distance = (seq - anchor) | 0;
    const expected = BigInt.asUintN(64, anchorFrame + BigInt(distance) * BigInt(this.framesPerPacket));
    const slot = seq & (this.capacity - 1);
    if(frame!==expected)return this.drop('invalidDrops');
    // Observe arrival cadence in render-clock frames (not network RTT).
    // Only numeric/timing aggregates, no PCM samples or identifiers.
    const arrival=this.stats.renderClockFrames;
    if(this.lastArrivalFrame!==null) {
      this.stats.maxArrivalGapFrames=Math.max(this.stats.maxArrivalGapFrames,arrival-this.lastArrivalFrame);
      this.arrivalBurst=arrival===this.lastArrivalFrame?this.arrivalBurst+1:1;
    } else this.arrivalBurst=1;
    this.lastArrivalFrame=arrival;
    this.stats.maxArrivalBurstPackets=Math.max(this.stats.maxArrivalBurstPackets,this.arrivalBurst);
    if(distance<0&&(this.started||this.played||distance<=-this.capacity))return this.drop('lateDrops');
    if(distance>=this.capacity)return this.tryRecovery(packet,distance);
    if(this.occupied[slot])return this.drop('duplicateDrops');
    if (distance < 0) {
      for (let i = 0; i < this.capacity; i++)
        if (this.occupied[i] && ((this.sequences[i] - seq) >>> 0) >= this.capacity)
          return this.drop('farDrops');
    }
    // Ordinary in-window media wins over unconfirmed recovery candidates.
    if(this.recoveryCount)this.clearRecovery();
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
    this.stats.highWater=Math.max(this.stats.highWater,this.count);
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
    this.nextFrameLo = (oldLo + this.framesPerPacket) >>> 0;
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
      if(this.comfort){
        this.gapFromL=this.lastL;this.gapFromR=this.lastR;
        const following=this.next&(this.capacity-1);
        const nextKnown=this.occupied[following]&&this.sequences[following]===this.next;
        this.gapToL=nextKnown&&!this.muted?this.slots[following][0]/this.scale:0;
        this.gapToR=nextKnown&&!this.muted?this.slots[following][1]/this.scale:0;
      }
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
    this.meterSamples+=left.length*2;
    this.stats.renderClockFrames+=left.length;
    let written = 0;
    while (written < left.length) {
      if (this.offset >= this.framesPerPacket && !this.selectNext()) {
        left.fill(0, written); right.fill(0, written);
        const silent=left.length-written;
        if(this.comfort&&this.played&&!this.muted){
          if(this.underrunFrames===0){this.underFromL=this.lastL;this.underFromR=this.lastR;this.underrunRampOffset=0;}
          const count=Math.max(0,Math.min(silent,this.rampFrames-this.underrunRampOffset));
          for(let i=0;i<count;i++){
            const g=1-(this.underrunRampOffset+i+1)/this.rampFrames;
            const l=this.underFromL*g,r=this.underFromR*g;
            left[written+i]=l;right[written+i]=r;
            this.meterPeak=Math.max(this.meterPeak,Math.abs(l),Math.abs(r));this.meterEnergy+=l*l+r*r;
          }
          this.underrunRampOffset+=count;
          this.stats.concealedUnderrunFrames+=count;
        }
        this.lastL=left[left.length-1]||0;this.lastR=right[right.length-1]||0;
        this.stats.bufferedSilenceFrames += silent;
        if(this.played){
          this.stats.postStartSilenceFrames+=silent;
          if(this.underrunFrames===0)this.stats.underruns++;
          const prior=this.underrunFrames;
          this.underrunFrames+=silent;
          // Grow the prebuffer only once during a genuine sustained (~5ms)
          // rendered underrun. Arrival jitter or one missing packet does not
          // change target. No mid-media time/clock changes; new target takes
          // effect during rebuffering. Never exceed a fixed user-mode ceiling.
          if(prior<PCM_FRAMES*2 && this.underrunFrames>=PCM_FRAMES*2 && this.target<this.maxTarget) {
            this.target=Math.min(this.maxTarget,this.target+this.adaptiveStep);
            this.stats.targetIncreases++;
          }
        } else this.stats.preStartSilenceFrames+=silent;
        break;
      }
      const take = Math.min(this.framesPerPacket - this.offset, left.length - written);
      this.underrunFrames=0;
      if(!this.currentGap)this.stats.playedPacketFrames+=take;
      if (this.muted || this.currentGap) {
        left.fill(0, written, written + take);
        right.fill(0, written, written + take);
        if(this.comfort&&this.currentGap&&!this.muted){
          for(let i=0;i<take;i++){
            const pos=this.offset+i;
            let l=0,r=0;
            if(pos<this.rampFrames){
              const g=1-(pos+1)/this.rampFrames;
              l=this.gapFromL*g;r=this.gapFromR*g;
              this.stats.concealedGapFrames++;
            }else if(pos>=this.framesPerPacket-this.rampFrames){
              const g=(pos-(this.framesPerPacket-this.rampFrames)+1)/this.rampFrames;
              l=this.gapToL*g;r=this.gapToR*g;
              this.stats.concealedGapFrames++;
            }
            left[written+i]=l;right[written+i]=r;
            this.meterPeak=Math.max(this.meterPeak,Math.abs(l),Math.abs(r));this.meterEnergy+=l*l+r*r;
          }
        }
      } else {
        for (let i = 0; i < take; i++) {
          const at = (this.offset + i) * 2;
          const l=this.current[at]/this.scale,r=this.current[at+1]/this.scale;
          left[written+i]=l;right[written+i]=r;
          if(l!==0||r!==0)this.stats.nonzeroRenderedFrames++;
          this.meterPeak=Math.max(this.meterPeak,Math.abs(l),Math.abs(r));
          this.meterEnergy+=l*l+r*r;
        }
      }
      this.lastL=left[written+take-1]||0;this.lastR=right[written+take-1]||0;
      written += take;
      this.offset += take;
      this.stats.mediaFrames += take;
    }
  }

  // Coarse aggregate only; never export samples, spectra or waveforms.
  snapshotStats() {
    const db=x=>x>0?Math.max(-120,Math.min(0,Math.round(20*Math.log10(x)))):-120;
    const result={...this.stats,target:this.target,targetFloor:this.targetFloor,maxTarget:this.maxTarget,capacity:this.capacity,
      queued:this.count,recoveryPending:this.recoveryCount,
      renderPeakDbfs:this.meterSamples?db(this.meterPeak):null,
      renderRmsDbfs:this.meterSamples?db(Math.sqrt(this.meterEnergy/this.meterSamples)):null};
    this.meterSamples=this.meterPeak=this.meterEnergy=0;
    return result;
  }
}

// Explicit owner authorization, exact AudioContext sample rate and stereo
// output only.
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
        } else if (data?.type === 'concealment') {
          if(this.playout.setConcealment(data.mode))this.port.postMessage({type:'concealment',mode:this.playout.comfort?'comfort':'strict'});
        } else if (data?.type === 'mute') this.playout.setMuted(data.muted);
        else if (data?.type === 'reset') { this.playout.reset(); this.primedSent = false; }
        else if (data?.type === 'stop') this.playout.stop();
        else if (data?.type === 'stats') this.port.postMessage({type:'stats', stats:this.playout.snapshotStats()});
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
