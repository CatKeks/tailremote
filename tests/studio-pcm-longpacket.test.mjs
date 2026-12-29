import test from 'node:test';
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {PCM_LONG_VERSION,PCM_LONG_MAX_BYTES,pcmFrames,pcmFormat,pcmWireVersion,isPCMFormat,samePCMFormat,packetBytes,encodePCM,decodePCM,negotiatePCM} from '../web/pcm-audio-wire.js';
import {StudioPCMPlayout} from '../web/studio-pcm-playout-worklet.js';
for(const rate of [44100,48000])for(const bits of [16,24]){
  const frames=bits===16?240:160,format={version:3,rate,bits,frames},prior={rate,bits},scale=bits===16?32768:8388608;
  const packet=i=>({format,sequence:(0xfffffffe+i)>>>0,frameStart:BigInt.asUintN(64,0xffffffffffffff00n+BigInt(i*frames)),
    samples:Int32Array.from({length:frames*2},(_,j)=>j===0?-scale:j===1?scale-1:(i*17+j*3)%1000-500)});
  test('TRP3 exact signed samples / version-disjoint '+rate+'/'+bits,()=>{
    assert(isPCMFormat(format));assert.equal(pcmWireVersion(format),PCM_LONG_VERSION);assert.equal(pcmFrames(format),frames);
    assert.equal(packetBytes(format),PCM_LONG_MAX_BYTES);assert(!samePCMFormat(format,prior));
    const p=packet(2),bytes=encodePCM(p),back=decodePCM(bytes,format);
    assert.equal(new DataView(bytes).getUint32(0,true),0x33505254);assert.equal(new DataView(bytes).getUint16(14,true),frames);
    assert.deepEqual(back,p);assert.equal(decodePCM(bytes,prior),null);
    const bad=bytes.slice(0);new DataView(bad).setUint32(0,0x32505254,true);assert.equal(decodePCM(bad,format),null);
    const badFrames=bytes.slice(0);new DataView(badFrames).setUint16(14,120,true);assert.equal(decodePCM(badFrames,format),null);
    assert(!isPCMFormat({...format,frames:120}));assert(!isPCMFormat({...format,version:2}));
    const caps={pcmVersion:3,enabled:true,formats:[format]},legacy={pcmVersion:2,enabled:true,formats:[prior]};
    assert.deepEqual(negotiatePCM(caps,caps,format),format);assert.equal(negotiatePCM(caps,legacy,format),null);
  });
  test('TRP3 playout exact across wrap/gap/quantum and hard gate '+rate+'/'+bits,()=>{
    const playout=new StudioPCMPlayout({format,renderRate:rate,authorized:true,target:2,capacity:8});
    const p0=packet(0),p1=packet(1),p3=packet(3);
    assert(playout.push(p1));assert(playout.push(p0));assert(playout.push(p3));
    assert(!playout.push({...p0,format:prior}));assert(!playout.push(p0));
    const left=[],right=[];
    for(let offset=0;offset<4*frames;){
      const n=Math.min(127,4*frames-offset),l=new Float32Array(n),r=new Float32Array(n);playout.render(l,r);left.push(...l);right.push(...r);offset+=n;
    }
    const expected=[p0,p1,null,p3];
    for(let n=0;n<4*frames;n++){
      const p=expected[Math.floor(n/frames)],i=(n%frames)*2;
      assert.equal(left[n],p?p.samples[i]/scale:0);assert.equal(right[n],p?p.samples[i+1]/scale:0);
    }
    const stats=playout.snapshotStats();assert.equal(stats.gaps,1);assert.equal(stats.playedPacketFrames,3*frames);
    playout.stop();assert(!playout.push(packet(4)));
    const l=new Float32Array(128).fill(1),r=l.slice();playout.render(l,r);assert(l.every(v=>v===0)&&r.every(v=>v===0));
  });
}

test('native TRP3 C codec bidirectional exact interoperability all four profiles',{skip:!process.env.STUDIO_PCM_LONG_NATIVE_FIXTURE},()=>{
  const exe=process.env.STUDIO_PCM_LONG_NATIVE_FIXTURE;
  for(const rate of [44100,48000])for(const bits of [16,24]){
    const frames=bits===16?240:160,format={version:3,rate,bits,frames},lo=bits===16?-32768:-8388608,hi=-lo-1;
    const packet={format,sequence:0xffffffff,frameStart:0xfedcba9876543210n,
      samples:Int32Array.from({length:frames*2},(_,i)=>[lo,hi,-1,0,1,lo+i,hi-i,-i*17][i%8])};
    const args=[String(rate),String(bits)],emitted=spawnSync(exe,['emit',...args]);
    assert.equal(emitted.status,0,String(emitted.stderr));assert.equal(emitted.stdout.length,984);
    const ab=emitted.stdout.buffer.slice(emitted.stdout.byteOffset,emitted.stdout.byteOffset+emitted.stdout.byteLength);
    assert.deepEqual(decodePCM(ab,format),packet);
    assert.deepEqual(Buffer.from(encodePCM(packet)),emitted.stdout);
    const checked=spawnSync(exe,['check',...args],{input:Buffer.from(encodePCM(packet))});
    assert.equal(checked.status,0,String(checked.stderr));
  }
});
