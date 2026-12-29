import test from 'node:test';
import assert from 'node:assert/strict';
import {StudioPCMPlayout} from '../web/studio-pcm-playout-worklet.js';
import {studioBufferConfig, normalizeStudioBufferMode} from '../web/studio-pcm-session.js';

// Deterministic rendered-frame simulation of the actual playout class. Packet
// creation emulates 10ms shared-capture bursts, then independent bounded
// variable delivery latency/reorder, optional loss, and separate source clock.
// This does NOT emulate physical WAN SCTP congestion or device clock accuracy.
function simulate({rate=44100,bits=16,mode='legacy',seconds=30,drift=0,jitter=0,spike=0,loss=0,seed=1337}={}){
  const rng=()=>{seed=(Math.imul(seed,1664525)+1013904223)|0;return (seed>>>0)/4294967296};
  const format={rate,bits}, sample=new Int32Array(240).fill(10000);
  const period=120000/(rate*(1+drift/1e6));
  const events=[];
  let batch=0,j=0;
  for(let seq=0;(seq+1)*period<seconds*1000;seq++){
    const sourceTime=(seq+1)*period;
    const nextBatch=Math.ceil(sourceTime/10);
    if(nextBatch!==batch){batch=nextBatch;j=jitter?rng()*jitter:0;if(spike&&rng()<0.03)j+=spike;}
    if(loss&&rng()<loss)continue;
    events.push({seq,arrival:batch*10+20+j+rng()*2});
  }
  events.sort((a,b)=>a.arrival-b.arrival||a.seq-b.seq);
  const config=mode==='legacy'?{target:8,capacity:32}:studioBufferConfig(mode);
  const p=new StudioPCMPlayout({format,renderRate:rate,authorized:true,...config});
  let i=0,frames=0;
  const left=new Float32Array(128),right=new Float32Array(128);
  while(frames<seconds*rate){
    const t=frames*1000/rate;
    while(i<events.length&&events[i].arrival<=t){
      const seq=events[i++].seq;
      p.push({format,sequence:seq,frameStart:BigInt(seq)*120n,samples:sample});
    }
    p.render(left,right);frames+=128;
  }
  const s=p.snapshotStats();
  assert(s.highWater<=config.capacity && s.queued<=config.capacity);
  assert(s.target>=config.target && s.target<=(config.maxTarget??config.target));
  assert.equal(s.preStartSilenceFrames+s.postStartSilenceFrames,s.bufferedSilenceFrames);
  const metrics={rate,bits,mode,seconds,drift,loss,received:i,gaps:s.gaps,late:s.lateDrops,far:s.farDrops,
    underruns:s.underruns,target:s.target,targetIncreases:s.targetIncreases,high:s.highWater,
    preMs:Math.round(s.preStartSilenceFrames*1000/rate),postMs:Math.round(s.postStartSilenceFrames*1000/rate),
    maxArrivalGapMs:Math.round(s.maxArrivalGapFrames*1000/rate),maxBurst:s.maxArrivalBurstPackets};
  console.log('Studio rendered-clock simulation',JSON.stringify(metrics));
  return s;
}

test('PCM buffer mode options are bounded; invalid saved mode defaults to balanced',()=>{
  assert.equal(normalizeStudioBufferMode('__proto__'),'balanced');
  assert.equal(normalizeStudioBufferMode(null),'balanced');
  assert.deepEqual(studioBufferConfig('low'),{target:8,maxTarget:24,capacity:64,adaptiveStep:4});
  assert.deepEqual(studioBufferConfig('balanced'),{target:24,maxTarget:40,capacity:128,adaptiveStep:4});
  assert.deepEqual(studioBufferConfig('robust'),{target:40,maxTarget:56,capacity:128,adaptiveStep:4});
});
test('actual 44.1/16 playout: balanced and robust absorb seeded delivery jitter without hiding true loss',()=>{
  const net={jitter:40,spike:25};
  const legacy=simulate(net), low=simulate({...net,mode:'low'}),
    balanced=simulate({...net,mode:'balanced'}), robust=simulate({...net,mode:'robust'});
  assert(legacy.lateDrops>0&&legacy.gaps>0&&legacy.underruns>0);
  assert(low.targetIncreases>0&&low.target>8);
  for(const s of [balanced,robust]){
    assert.equal(s.lateDrops,0); assert.equal(s.farDrops,0);
    assert.equal(s.gaps,0); assert.equal(s.underruns,0);
    assert.equal(s.postStartSilenceFrames,0);
  }
  assert(robust.preStartSilenceFrames>balanced.preStartSilenceFrames); // actual tradeoff
  const lost=simulate({...net,mode:'balanced',loss:.01});
  assert(lost.gaps>0); assert.equal(lost.lateDrops,0); assert.equal(lost.farDrops,0);
});
test('actual 48/24 mode handles capture batches and over-time delay with same bounded policy',()=>{
  const s=simulate({rate:48000,bits:24,mode:'robust',jitter:40,spike:25});
  assert.equal(s.lateDrops,0); assert.equal(s.gaps,0); assert.equal(s.underruns,0);
  assert(s.maxArrivalBurstPackets>1);
});
test('separate +/-500ppm source clocks: more headroom and adaptive buffering, NOT clock synchronization',()=>{
  const slow=simulate({seconds:240,drift:-500});
  const adaptive=simulate({seconds:240,drift:-500,mode:'low'});
  assert(adaptive.underruns<slow.underruns&&adaptive.targetIncreases>0);
  // No drift DSP: the real deficit still has to be represented by silence.
  assert(adaptive.postStartSilenceFrames>0);
  const fast=simulate({seconds:240,drift:500});
  const robust=simulate({seconds:240,drift:500,mode:'robust'});
  assert(fast.farDrops>0); assert.equal(robust.farDrops,0);
  // Faster source accumulates extra latency; report that rather than claiming
  // a fixed target or bit-perfect long-run clock correction.
  assert(robust.queued>robust.target);
});