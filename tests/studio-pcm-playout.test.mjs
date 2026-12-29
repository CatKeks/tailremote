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
