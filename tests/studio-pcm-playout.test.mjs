import test from 'node:test';
import assert from 'node:assert/strict';
import {StudioPCMPlayout} from '../web/studio-pcm-playout-worklet.js';
import {PCM_FRAMES, PCM_SAMPLES} from '../web/pcm-audio-wire.js';

const profiles = [44100, 48000].flatMap(rate => [16, 24].map(bits => ({rate,bits})));
const makePacket = (format, i, startSeq = 0, startFrame = 0n) => {
  const scale = format.bits === 16 ? 32768 : 8388608;
  const samples = Int32Array.from({length:PCM_SAMPLES}, (_, j) => j === 0 ? -scale : j === 1 ? scale - 1 :
    ((i * 31 + j * 19) % 1000) - 500);
  return {format,sequence:(startSeq + i) >>> 0,frameStart:BigInt.asUintN(64,startFrame + BigInt(i*PCM_FRAMES)),samples};
};
const render = (p, frames) => {
  const l = new Float32Array(frames), r = new Float32Array(frames);
  p.render(l,r);
  return [l,r];
};
const expected = (packets, format, channel) => Float32Array.from(
  packets.flatMap(p => p ? Array.from({length:PCM_FRAMES},(_,i)=>p.samples[i*2+channel]/(format.bits===16?32768:8388608)) :
    Array(PCM_FRAMES).fill(0)));
const concat = (a, b) => Float32Array.from([...a,...b]);

test('all four wire profiles render exact signed stereo across quantum boundaries and wrap', () => {
  for (const format of profiles) {
    const p = new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:3,capacity:8});
    const packets = Array.from({length:3},(_,i)=>makePacket(format,i,0xfffffffe,0xffffffffffffff88n));
    assert.equal(p.push(packets[1]),true);
    assert.equal(p.push(packets[0]),true);
    assert.equal(p.push(packets[2]),true);
    assert.equal(p.push(packets[1]),false);
    let [l,r] = render(p,128);
    for (const n of [1,64,167]) {
      const [a,b]=render(p,n); l=concat(l,a);r=concat(r,b);
    }
    assert.equal(l.length,3*PCM_FRAMES);
    assert.deepEqual(l,expected(packets,format,0));
    assert.deepEqual(r,expected(packets,format,1));
    assert.equal(p.stats.mediaFrames,360);
    assert.equal(p.stats.gaps,0);
    assert.deepEqual(render(p,128),[new Float32Array(128),new Float32Array(128)]);
  }
});

test('gap inserts exactly 120 zero stereo frames; late packet and malformed profile ignored', () => {
  const format=profiles[3];
  const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:2,capacity:8});
  const p0=makePacket(format,0),p1=makePacket(format,1),p2=makePacket(format,2);
  p.push(p0);
  assert.equal(p.push({...p2,frameStart:123n}),false);
  assert.equal(p.push({...p2,format:profiles[0]}),false);
  assert.equal(p.push(p2),true);
  const [l,r]=render(p,360);
  assert.deepEqual(l,expected([p0,null,p2],format,0));
  assert.deepEqual(r,expected([p0,null,p2],format,1));
  assert.equal(p.stats.gaps,1);
  assert.equal(p.push(p1),false);
  // After empty, rebuffer until target is met without replaying old packets.
  const p3=makePacket(format,3),p4=makePacket(format,4);
  p.push(p3);
  assert.deepEqual(render(p,10),[new Float32Array(10),new Float32Array(10)]);
  p.push(p4);
  assert.deepEqual(render(p,240),[expected([p3,p4],format,0),expected([p3,p4],format,1)]);
});

test('muting consumes media time; stop irreversible and disabled owner cannot play', () => {
  const format=profiles[1];
  const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:1,capacity:4});
  const p0=makePacket(format,0),p1=makePacket(format,1);
  p.push(p0);p.push(p1);p.setMuted(true);
  assert.deepEqual(render(p,120),[new Float32Array(120),new Float32Array(120)]);
  p.setMuted(false);
  assert.deepEqual(render(p,120),[expected([p1],format,0),expected([p1],format,1)]);
  assert.equal(p.stats.mediaFrames,240);
  p.stop();
  p.reset();
  assert.equal(p.push(makePacket(format,10)),false);
  assert.deepEqual(render(p,120),[new Float32Array(120),new Float32Array(120)]);
  const disabled=new StudioPCMPlayout({format,renderRate:format.rate,authorized:false});
  assert.equal(disabled.push(p0),false);
  assert.deepEqual(render(disabled,120),[new Float32Array(120),new Float32Array(120)]);
  assert.throws(()=>new StudioPCMPlayout({format,renderRate:48000}),RangeError);
});

test('bounded reorder; slot copy cannot be overwritten while rendering; explicit rebase only', () => {
  const format=profiles[2];
  const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:1,capacity:2});
  const first=makePacket(format,0), saved=first.samples.slice();
  p.push(first);
  first.samples.fill(0); // slot owns samples
  const [l0,r0]=render(p,1); // packet current still selected
  const next=makePacket(format,1),later=makePacket(format,2);
  assert.equal(p.push(later),true); // reuses the slot from packet 0
  assert.equal(p.push(makePacket(format,4)),false); // out of window
  assert.equal(p.push(next),true);
  const [l1,r1]=render(p,119);
  assert.deepEqual(concat(l0,l1),expected([{...first,samples:saved}],format,0));
  assert.deepEqual(concat(r0,r1),expected([{...first,samples:saved}],format,1));
  assert.deepEqual(render(p,240),[expected([next,later],format,0),expected([next,later],format,1)]);
  assert.equal(p.push(makePacket(format,1000)),false);
  p.reset();
  const rebased=makePacket(format,1000);
  assert.equal(p.push(rebased),true);
  assert.deepEqual(render(p,120),[expected([rebased],format,0),expected([rebased],format,1)]);
});

test('real underrun then >=32 packet discontinuity recovers exact nonzero stereo after coherent reordered evidence',()=>{
  for(const format of profiles){
    const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:4,capacity:32});
    const initial=Array.from({length:4},(_,i)=>makePacket(format,i));
    for(const v of initial)assert(p.push(v));
    assert.deepEqual(render(p,480),[expected(initial,format,0),expected(initial,format,1)]);
    assert.deepEqual(render(p,960),[new Float32Array(960),new Float32Array(960)]);
    assert.equal(p.stats.underruns,1);
    // Invalid/stale, excessive jump and a single future candidate cannot reset.
    assert.equal(p.push(makePacket(format,2)),false);
    assert.equal(p.push({...makePacket(format,40),frameStart:1n}),false);
    assert.equal(p.push(makePacket(format,5000)),false);
    assert.equal(p.push(makePacket(format,41)),false);
    assert.equal(p.stats.reanchors,0);
    assert.equal(p.next,4);
    assert.equal(p.push(makePacket(format,41)),false);
    assert.equal(p.push(makePacket(format,40)),false);
    assert.equal(p.stats.reanchors,0);
    assert.equal(p.push(makePacket(format,42)),true);
    assert.equal(p.stats.reanchors,1);
    assert.equal(p.stats.skippedPackets,36);
    assert.equal(p.next,40);
    assert.equal(p.count,3);
    assert.equal(p.push(makePacket(format,43)),true);
    const resumed=Array.from({length:4},(_,i)=>makePacket(format,40+i));
    assert.deepEqual(render(p,480),[expected(resumed,format,0),expected(resumed,format,1)]);
    assert.equal(p.stats.playedPacketFrames,960);
    assert.equal(p.stats.nonzeroRenderedFrames,960);
    assert.equal(p.stats.gaps,0);
    assert.equal(p.push(makePacket(format,41)),false);
    const stats=p.snapshotStats();
    assert.equal(stats.renderPeakDbfs,0);
    assert(stats.renderRmsDbfs<0);
    assert(stats.bufferedSilenceFrames>=960);
    assert.equal(stats.target,4);
    assert(stats.highWater<=32);
    assert.equal(stats.recoveryPending,0);
  }
});
test('single far candidate is not committed; in-window refill wins, disabled cannot re-anchor',()=>{
  const format=profiles[3],p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:2,capacity:32});
  p.push(makePacket(format,0));p.push(makePacket(format,1));render(p,240);
  // No actual underrun yet, so even consecutive far packets cannot rebase.
  for(let i=40;i<43;i++)assert.equal(p.push(makePacket(format,i)),false);
  assert.equal(p.stats.reanchors,0);
  render(p,600);
  assert.equal(p.push(makePacket(format,40)),false);
  assert.equal(p.recoveryCount,1);
  assert.equal(p.push(makePacket(format,2)),true);
  assert.equal(p.recoveryCount,0);
  assert.equal(p.push(makePacket(format,3)),true);
  assert.deepEqual(render(p,240),[expected([makePacket(format,2),makePacket(format,3)],format,0),expected([makePacket(format,2),makePacket(format,3)],format,1)]);
  assert.equal(p.stats.reanchors,0);
  p.stop();render(p,1000);
  for(let i=100;i<104;i++)assert.equal(p.push(makePacket(format,i)),false);
  assert.equal(p.stats.reanchors,0);
  assert.deepEqual(render(p,120),[new Float32Array(120),new Float32Array(120)]);
});
test('digital silence is real rendered media, not buffering stall',()=>{
  const format=profiles[3],p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:1,capacity:32});
  const q=makePacket(format,0);q.samples.fill(0);assert(p.push(q));
  render(p,120);
  const stats=p.snapshotStats();
  assert.equal(stats.playedPacketFrames,120);
  assert.equal(stats.nonzeroRenderedFrames,0);
  assert.equal(stats.bufferedSilenceFrames,0);
  assert.equal(stats.renderPeakDbfs,-120);
  assert.equal(stats.renderRmsDbfs,-120);
});

test('adaptive buffer only grows on sustained rendered underrun, within fixed limits, no replay',()=>{
  const format=profiles[0],p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,
    target:2,maxTarget:6,capacity:8,adaptiveStep:2});
  render(p,128);
  assert.equal(p.stats.preStartSilenceFrames,128);
  assert.equal(p.target,2);
  p.push(makePacket(format,0));p.push(makePacket(format,1));
  assert.deepEqual(render(p,240),[expected([makePacket(format,0),makePacket(format,1)],format,0),expected([makePacket(format,0),makePacket(format,1)],format,1)]);
  assert.equal(p.stats.maxArrivalBurstPackets,2);
  render(p,239); assert.equal(p.target,2);
  render(p,1); assert.equal(p.target,4);
  assert.equal(p.stats.targetIncreases,1);
  render(p,960); assert.equal(p.target,4); // one increase per sustained episode
  assert.equal(p.stats.postStartSilenceFrames,1200);
  assert.equal(p.push(makePacket(format,1)),false); // late cannot reset renderer
  for(let i=2;i<5;i++)p.push(makePacket(format,i));
  assert.deepEqual(render(p,128),[new Float32Array(128),new Float32Array(128)]);
  p.push(makePacket(format,5));
  const resumed=Array.from({length:4},(_,i)=>makePacket(format,i+2));
  assert.deepEqual(render(p,480),[expected(resumed,format,0),expected(resumed,format,1)]);
  render(p,240); assert.equal(p.target,6); assert.equal(p.stats.targetIncreases,2);
  render(p,480); assert.equal(p.target,6);
  const stats=p.snapshotStats();
  assert.equal(stats.targetFloor,2); assert.equal(stats.maxTarget,6); assert.equal(stats.capacity,8);
  assert.equal(stats.preStartSilenceFrames+stats.postStartSilenceFrames,stats.bufferedSilenceFrames);
  assert(stats.maxArrivalGapFrames>0);
  p.stop(); p.reset();
  assert.equal(p.push(makePacket(format,6)),false); // disabled remains disabled
  assert.deepEqual(render(p,120),[new Float32Array(120),new Float32Array(120)]);
  assert.throws(()=>new StudioPCMPlayout({format,renderRate:format.rate,target:8,maxTarget:129,capacity:128}),RangeError);
  assert.throws(()=>new StudioPCMPlayout({format,renderRate:format.rate,target:8,capacity:256}),RangeError);
});
