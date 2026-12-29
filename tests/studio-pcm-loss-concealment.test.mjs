import test from 'node:test';
import assert from 'node:assert/strict';
import {StudioPCMPlayout} from '../web/studio-pcm-playout-worklet.js';
import {pcmFrames} from '../web/pcm-audio-wire.js';

const profiles=[{version:3,rate:44100,bits:16,frames:240},{version:3,rate:48000,bits:24,frames:160}];
function packet(format, sequence, silent=false){
  const n=pcmFrames(format),scale=2**(format.bits-1),samples=new Int32Array(n*2);
  for(let i=0;i<n&&!silent;i++){
    const t=(sequence*n+i)/format.rate;
    samples[i*2]=Math.round(scale*(.42*Math.sin(2*Math.PI*181*t)+.20*Math.cos(2*Math.PI*503*t)));
    samples[i*2+1]=Math.round(scale*(.35*Math.cos(2*Math.PI*293*t)+.19*Math.sin(2*Math.PI*421*t)));
  }
  return {format,sequence,frameStart:BigInt(sequence*n),samples};
}
function render(playout,frames){
 const l=new Float32Array(frames),r=new Float32Array(frames);
 for(let i=0;i<frames;i+=128){
   playout.render(l.subarray(i,Math.min(frames,i+128)),r.subarray(i,Math.min(frames,i+128)));
 }
 return [l,r];
}
function metric(out,n,missing,total){
 let peak=0,sum=0,count=0;
 for(let seq=1;seq<total;seq++){
   if(!missing.has(seq)&&!missing.has(seq-1))continue;
   for(const c of out){const d=Math.abs(c[seq*n]-c[seq*n-1]);peak=Math.max(peak,d);sum+=d*d;count++;}
 }
 return {peak,rms:Math.sqrt(sum/count)};
}
for(const format of profiles){
 test(`missing-only optional comfort, exact packets and unchanged loss accounting ${format.rate}/${format.bits}`,()=>{
   const n=pcmFrames(format),missing=new Set([5,12,22,23,34]),total=48;
   const mk=(mode,silent=false)=>{
     const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:8,capacity:64,concealment:mode});
     for(let i=0;i<total;i++)if(!missing.has(i))assert.equal(p.push(packet(format,i,silent)),true);
     return p;
   };
   const strict=mk('strict'),comfort=mk('comfort');
   const a=render(strict,total*n),b=render(comfort,total*n);
   const sa=strict.snapshotStats(),sb=comfort.snapshotStats(),m1=metric(a,n,missing,total),m2=metric(b,n,missing,total);
   assert.equal(sa.gaps,missing.size);assert.equal(sb.gaps,sa.gaps);
   assert.equal(sb.playedPacketFrames,(total-missing.size)*n);assert.equal(sb.mediaFrames,total*n);
   assert.equal(sb.playedPacketFrames,sa.playedPacketFrames);assert.equal(sb.renderClockFrames,sa.renderClockFrames);
   assert.equal(sb.dropped,sa.dropped);assert.equal(sb.underruns,sa.underruns);
   assert.ok(sb.concealedGapFrames>0&&sb.concealedGapFrames<=missing.size*2*comfort.rampFrames);
   assert.equal(sa.concealedGapFrames,0);
   for(let seq=0;seq<total;seq++) {
     const original=packet(format,seq).samples,scale=2**(format.bits-1);
     for(let i=0;i<n;i++)for(let ch=0;ch<2;ch++) {
       const at=seq*n+i;
       if(missing.has(seq)){assert.equal(a[ch][at],0);if(i>=comfort.rampFrames&&i<n-comfort.rampFrames)assert.equal(b[ch][at],0);}
       else {assert.equal(a[ch][at],original[i*2+ch]/scale);assert.equal(b[ch][at],a[ch][at]);}
     }
   }
   assert.ok(m2.peak<m1.peak*.12,`peak ${m1.peak} -> ${m2.peak}`);
   assert.ok(m2.rms<m1.rms*.12,`rms ${m1.rms} -> ${m2.rms}`);
   const silent=render(mk('comfort',true),total*n);
   assert.ok(silent.every(ch=>ch.every(v=>v===0)));
   console.log('Missing-only comfort benchmark',JSON.stringify({format,missingPackets:sb.gaps,missingFrames:sb.mediaFrames-sb.playedPacketFrames,rampFrames:comfort.rampFrames,strict:m1,comfort:m2,alteredReceivedFrames:0}));
 });
 test(`underrun ramp is bounded and not a fake packet, mute/reset exact zero ${format.rate}/${format.bits}`,()=>{
   const n=pcmFrames(format);
   const mk=mode=>{const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:2,capacity:64,concealment:mode});p.push(packet(format,0));p.push(packet(format,1));return p;};
   const a=mk('strict'),b=mk('comfort');
   const strict=render(a,2*n+256),comfort=render(b,2*n+256);
   const m=out=>Math.max(...out.map(c=>Math.abs(c[2*n]-c[2*n-1])));
   assert.ok(m(comfort)<m(strict)*.12);
   assert.ok(comfort.every(c=>c.subarray(2*n+b.rampFrames).every(v=>v===0)));
   const x=a.snapshotStats(),y=b.snapshotStats();
   assert.equal(x.gaps,y.gaps);assert.equal(y.playedPacketFrames,2*n);assert.equal(y.underruns,1);assert.equal(y.postStartSilenceFrames,256);
   assert.equal(x.postStartSilenceFrames,y.postStartSilenceFrames);assert.equal(y.concealedUnderrunFrames,b.rampFrames);
   b.setMuted(true);assert.ok(render(b,256).every(c=>c.every(v=>v===0)));
   b.stop();assert.ok(render(b,256).every(c=>c.every(v=>v===0)));
   console.log('Underrun comfort benchmark',JSON.stringify({format,strictBoundary:m(strict),comfortBoundary:m(comfort),missingFrames:y.postStartSilenceFrames,syntheticEligibleFrames:y.concealedUnderrunFrames}));
 });
}

test('comfort is explicit, default strict, and hard mute clears in-progress synthetic tail',()=>{
  const format=profiles[0],n=pcmFrames(format);
  const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:2,capacity:8,concealment:'comfort'});
  p.push(packet(format,0));p.push(packet(format,2));p.push(packet(format,3));
  render(p,n+1);
  p.setMuted(true);assert.ok(render(p,4).every(c=>c.every(v=>v===0)));
  p.setMuted(false);assert.ok(render(p,n-5).every(c=>c.every(v=>v===0)));
  const next=render(p,n);
  const original=packet(format,2).samples;
  for(let i=0;i<n;i++)for(let ch=0;ch<2;ch++)assert.equal(next[ch][i],original[i*2+ch]/32768);
  const strict=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:2,capacity:8});
  strict.push(packet(format,0));strict.push(packet(format,2));
  assert.ok(render(strict,n*2).every(c=>c.subarray(n).every(v=>v===0)));
  assert.equal(strict.snapshotStats().concealedGapFrames,0);
});

test('switching modes mid-gap cannot revive a previous synthetic tail; valid PCM stays exact',()=>{
 const format=profiles[0],n=pcmFrames(format);
 const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:2,capacity:8,concealment:'comfort'});
 p.push(packet(format,0));p.push(packet(format,2));p.push(packet(format,3));
 render(p,n+1);
 assert.equal(p.setConcealment('strict'),true);
 assert.equal(p.setConcealment('comfort'),true);
 assert.ok(render(p,n-1).every(c=>c.every(v=>v===0)));
 const next=render(p,n),original=packet(format,2).samples;
 for(let i=0;i<n;i++)for(let ch=0;ch<2;ch++)assert.equal(next[ch][i],original[i*2+ch]/32768);
 assert.equal(p.setConcealment('invalid'),false);
 p.stop();assert.equal(p.setConcealment('comfort'),false);
 assert.ok(render(p,n).every(c=>c.every(v=>v===0)));
});

test('comfort is silent before startup prebuffer and does not synthesize first valid packet',()=>{
 const format=profiles[1],n=pcmFrames(format);
 const p=new StudioPCMPlayout({format,renderRate:format.rate,authorized:true,target:2,capacity:8,concealment:'comfort'});
 assert.ok(render(p,512).every(c=>c.every(v=>v===0)));
 p.push(packet(format,0));assert.ok(render(p,512).every(c=>c.every(v=>v===0)));
 p.push(packet(format,1));const got=render(p,n);
 const original=packet(format,0).samples,scale=8388608;
 for(let i=0;i<n;i++)for(let ch=0;ch<2;ch++)assert.equal(got[ch][i],original[i*2+ch]/scale);
 assert.equal(p.snapshotStats().concealedUnderrunFrames,0);
});
