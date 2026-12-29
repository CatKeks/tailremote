import test from 'node:test';
import assert from 'node:assert/strict';
import {chooseStudioPCM, prepareStudioPCM, inspectStudioPCM, studioPCMNeedsNewOffer, applyAudioLanePolicy, createPlayoutProgressGuard, normalizeAudioProfile, effectiveAudioProfile, AUDIO_PROFILES,parseAudioProfile,studioBufferConfig,createStudioCongestionGuard} from '../web/studio-pcm-session.js';
import {encodePCM, PCM_SAMPLES,pcmFrames} from '../web/pcm-audio-wire.js';

const profile={rate:48000,bits:24};
const host={platform:'windows',studioPCMVersion:2};
const longHost={...host,studioPCMLongVersion:3};
const offer={host,audio:true,search:'?studioPCM=48000-24',secureContext:true};
test('gates require host opt-in, exact Windows/Mac profile, explicit URL, audio and secure context',()=>{
  assert.deepEqual(chooseStudioPCM(offer),profile);
  for(const overrides of [
    {host:{platform:'windows'}},{host:{platform:'macos',studioPCMVersion:2}},
    {host:{platform:'windows',studioPCMVersion:1}},{audio:false},{secureContext:false},
    {search:''},{search:'?studioPCM=96000-24'},{search:'?studioPCM=48000-32'},
  ]) assert.equal(chooseStudioPCM({...offer,...overrides}),null);
  const mac={platform:'macos',studioPCMVersion:2,studioPCMRates:[48000]};
  assert.deepEqual(chooseStudioPCM({...offer,host:mac}),profile);
  assert.equal(chooseStudioPCM({...offer,host:mac,search:'?studioPCM=44100-24'}),null);
});

test('explicit quality preference all PCM profiles, mute/default-deny, legacy query precedence',()=>{
  const base={host,audio:true,search:'',secureContext:true};
  assert.equal(effectiveAudioProfile({}), 'opus');
  assert.equal(chooseStudioPCM(base),null);
  for(const key of AUDIO_PROFILES.filter(key=>key!=='opus')){
    const [rate,bits]=key.split('-').map(Number);
    const expected=key.endsWith('-long')?{version:3,rate,bits,frames:bits===16?240:160}:{rate,bits};
    assert.deepEqual(chooseStudioPCM({...base,host:longHost,audioProfile:key}),expected);
    if(key.endsWith('-long')){
      assert.equal(chooseStudioPCM({...base,audioProfile:key}),null);
      assert.equal(chooseStudioPCM({...base,host:{platform:'macos',studioPCMVersion:2,studioPCMLongVersion:3,studioPCMRates:[rate]},audioProfile:key}),null);
    }
    assert.equal(chooseStudioPCM({...base,audioProfile:key,audio:false}),null);
    assert.equal(chooseStudioPCM({...base,audioProfile:key,host:{platform:'windows'}}),null);
    assert.equal(chooseStudioPCM({...base,audioProfile:key,suppressed:true}),null);
  }
  assert.equal(chooseStudioPCM({...offer,audioProfile:'opus'}),null);
  assert.deepEqual(chooseStudioPCM({...offer,audioProfile:'44100-16'}),{rate:44100,bits:16});
  assert.equal(effectiveAudioProfile({search:offer.search,audioProfile:'opus'}),'opus');
  assert.equal(effectiveAudioProfile({search:offer.search,audioProfile:null}),'48000-24');
  assert.equal(normalizeAudioProfile('256'),null);
});
function fakeEnvironment({startFails=false,stopFails=false,wireProfile=profile}={}) {
  const events=new Map(), calls=[], states=[], fallback=[], posted=[], diagnostics=[], gainAtTransition=[];
  let gainNode=null,worklet=null;
  const channel={
    readyState:'open',bufferedAmount:0,binaryType:'',
    addEventListener(n,fn){if(!events.has(n))events.set(n,new Set());events.get(n).add(fn);},
    removeEventListener(n,fn){events.get(n)?.delete(fn);},
    emit(n,e){for(const fn of [...(events.get(n)??[])])fn(e);},
    close(){this.readyState='closed';this.emit('close',{});},
  };
  const pc={connectionState:'connected',createDataChannel(label,opts){assert.equal(label,wireProfile.version===3?'studio-pcm-v3':'studio-pcm-v2');assert.deepEqual(opts,{ordered:false,maxRetransmits:0});return channel;}};
  class Ctx {
    constructor(opts){this.sampleRate=opts.sampleRate;this.state='suspended';this.audioWorklet={addModule:async p=>assert.equal(p,'/studio-pcm-playout-worklet.js')};}
    createGain(){return gainNode={gain:{value:1},connect(){},disconnect(){}};}
    async resume(){this.state='running';}
    async close(){this.state='closed';}
  }
  class Node {
    constructor(){
      worklet=this;
      let accepted=0;
      this.port={postMessage:m=>{
        posted.push(m);
        if(m.type==='packet' && ++accepted===8) this.port.onmessage?.({data:{type:'primed'}});
      }};
    }
    connect(){} disconnect(){}
  }
  const api=async(path,method,body)=>{
    calls.push({path,method,body});
    if(body.start && startFails) throw new Error('start failed');
    if(!body.start && stopFails) throw new Error('stop failed');
    return {active:body.start};
  };
  return {pc,channel,calls,states,fallback,posted,diagnostics,gainAtTransition,gainValue:()=>gainNode.gain.value,
    emitStats:stats=>worklet.port.onmessage?.({data:{type:'stats',stats}}),opts:{pc,profile:wireProfile,api,
    onActive:v=>{states.push(v);gainAtTransition.push(gainNode.gain.value);},onFallback:r=>fallback.push(r),onDiagnostic:d=>diagnostics.push(d),AudioContextClass:Ctx,WorkletNodeClass:Node}};
}
function packets(channel,n=8,start=0) {
  for(let i=start;i<start+n;i++) channel.emit('message',{data:encodePCM({
    format:profile,sequence:i,frameStart:BigInt(i*120),samples:new Int32Array(PCM_SAMPLES)
  })});
}
test('no host start prior to matching acknowledged offer and explicit start, then mute/stop',async()=>{
  const env=fakeEnvironment();
  const s=await prepareStudioPCM(env.opts);
  assert(s);
  assert.equal(await s.start('id'),false);
  assert.equal(env.calls.length,0);
  packets(env.channel);
  assert.equal(env.posted.length,0);
  assert.equal(s.confirm({studioPCM:{version:2,...profile}}),true);
  assert.equal(env.calls.length,0);
  assert.equal(await s.start('id'),true);
  assert.equal(env.calls[0].path,'/api/sessions/id/studio');
  assert.deepEqual(env.calls[0].body,{start:true});
  assert.equal(s.active,false);
  packets(env.channel,7);
  assert.equal(s.active,false);
  packets(env.channel,1,7);
  assert.equal(s.active,true);
  assert.deepEqual(env.states,[true]);
  await s.stop();
  assert.equal(s.active,false);
  assert.deepEqual(env.states,[true,false]);
  assert.deepEqual(env.calls[1].body,{start:false});
  assert.equal(await s.start('id'),false);
});
test('unsupported answer stays Opus and closes Studio; no start request',async()=>{
  const env=fakeEnvironment(),s=await prepareStudioPCM(env.opts);
  assert.equal(s.confirm({studioPCM:{version:2,rate:44100,bits:24}}),false);
  assert.equal(await s.start('id'),false);
  assert.equal(env.calls.length,0);
  assert.equal(env.channel.readyState,'closed');
});
test('ambiguous capture start failure always attempts authenticated stop; failure asks retirement',async()=>{
  const env=fakeEnvironment({startFails:true,stopFails:true}),s=await prepareStudioPCM(env.opts);
  assert(s.confirm({studioPCM:{version:2,...profile}}));
  assert.equal(await s.start('id'),false);
  assert.deepEqual(env.calls.map(c=>c.body),[{start:true},{start:false}]);
  assert.deepEqual(env.fallback,[{stopFailed:true}]);
  assert.equal(s.active,false);
});

test('diagnostic request reasons never expose arbitrary query text',()=>{
  assert.equal(inspectStudioPCM({...offer,audio:false}).reason,'audio-disabled');
  assert.equal(inspectStudioPCM({...offer,host:{platform:'windows'}}).reason,'host-not-enabled');
  assert.equal(inspectStudioPCM({...offer,secureContext:false}).reason,'insecure-origin');
  assert.equal(inspectStudioPCM({...offer,suppressed:true}).reason,'stop-unconfirmed');
  const invalid=inspectStudioPCM({...offer,search:'?studioPCM=secret-data'});
  assert.equal(invalid.reason,'invalid-profile');
  assert.equal(invalid.requested,null);
  assert(!JSON.stringify(invalid).includes('secret-data'));
});
test('ack diagnostics and exact forwarded counters distinguish real PCM from channel existence',async()=>{
  const env=fakeEnvironment(), s=await prepareStudioPCM(env.opts);
  assert.equal(s.diagnostics().stage,'offer-ready');
  assert.equal(s.diagnostics().receivedPackets,0);
  assert.equal(s.confirm({studioPCM:{version:2,...profile}}),true);
  assert.deepEqual(s.diagnostics().selected,profile);
  assert.equal(s.diagnostics().stage,'waiting-gesture');
  packets(env.channel);
  assert.equal(s.diagnostics().receivedPackets,0);
  await s.start('id');
  assert.equal(s.diagnostics().stage,'awaiting-packets');
  packets(env.channel);
  assert.equal(s.diagnostics().stage,'active');
  assert.equal(s.diagnostics().receivedPackets,8);
  assert.equal(s.diagnostics().receivedBytes,8*744);
  await s.stop();
  assert.equal(s.diagnostics().stage,'stopped');
  assert.equal(s.diagnostics().receivedPackets,8);
});
test('missing ack and HTTP capture rejection have different safe fallback reasons',async()=>{
  const a=fakeEnvironment(), s=await prepareStudioPCM(a.opts);
  assert.equal(s.confirm({sessionID:'private',sdp:'private'}),false);
  assert.equal(s.diagnostics().stage,'fallback');
  assert.equal(s.diagnostics().reason,'offer-not-acknowledged');
  assert.equal(s.diagnostics().receivedBytes,0);
  assert(!JSON.stringify(s.diagnostics()).includes('private'));
  const b=fakeEnvironment(), original=b.opts.api;
  b.opts.api=(path,method,body)=>body.start?Promise.reject(Object.assign(new Error('private data'),{status:409})):original(path,method,body);
  const x=await prepareStudioPCM(b.opts);x.confirm({studioPCM:{version:2,...profile}});
  assert.equal(await x.start('id'),false);
  assert.equal(x.diagnostics().reason,'host-start-rejected-409');
  assert.equal(x.active,false);
  assert(!JSON.stringify(x.diagnostics()).includes('private data'));
});

test('unmuting opted-in Studio requires fresh offer, never on fallbacks or ordinary Opus',()=>{
  const status=inspectStudioPCM({...offer,audio:false});
  assert.equal(studioPCMNeedsNewOffer({...offer,status}),true);
  assert.equal(studioPCMNeedsNewOffer({...offer,status:{stage:'stopped',reason:'stopped-by-viewer'}}),true);
  assert.equal(studioPCMNeedsNewOffer({...offer,status,search:''}),false);
  assert.equal(studioPCMNeedsNewOffer({...offer,status,host:{platform:'windows'}}),false);
  assert.equal(studioPCMNeedsNewOffer({...offer,status:{stage:'fallback',reason:'offer-not-acknowledged'}}),false);
});

test('letter-of-intent lane policy hard-mutes Opus regardless of PCM or fallback',()=>{
  const video={muted:false};const tracks=[{enabled:true},{enabled:true}];
  const apply=(audioWanted,pcmActive,autoplayBlocked=false)=>applyAudioLanePolicy({video,tracks,audioWanted,pcmActive,autoplayBlocked});
  assert.deepEqual(apply(true,false),{opus:true,pcm:false});
  assert.deepEqual(apply(true,true),{opus:false,pcm:true});
  assert(video.muted && tracks.every(t=>!t.enabled));
  // User mutes while PCM active; subsequent late fallback cannot enable Opus.
  assert.deepEqual(apply(false,true),{opus:false,pcm:false});
  assert.deepEqual(apply(false,false),{opus:false,pcm:false});
  assert(video.muted && tracks.every(t=>!t.enabled));
  assert.deepEqual(apply(true,false,true),{opus:true,pcm:false});
  assert(video.muted); // browser's autoplay gate is independent of audio intent
  assert.deepEqual(apply(true,false,false),{opus:true,pcm:false});
  assert(!video.muted && tracks.every(t=>t.enabled));
});
test('PCM gain opens only after disabling Opus and closes before fallback or mute',async()=>{
  const env=fakeEnvironment();let wanted=true;
  const s=await prepareStudioPCM({...env.opts,isAudioWanted:()=>wanted});
  s.confirm({studioPCM:{version:2,...profile}});await s.start('id');packets(env.channel);
  assert(s.active);assert.equal(env.gainValue(),1);
  assert.deepEqual(env.gainAtTransition,[0]); // onActive disables Opus before gain opens
  wanted=false;await s.stop();
  assert.equal(s.active,false);assert.equal(env.gainValue(),0);assert.deepEqual(env.gainAtTransition,[0,0]);
  assert.equal(await s.start('id'),false);
});
test('late native start acknowledgement and late packets after user mute cannot enable PCM',async()=>{
  const env=fakeEnvironment();let wanted=true,resolveStart,markStart;
  const started=new Promise(r=>markStart=r);
  const api=async(path,method,body)=>{
    env.calls.push({path,method,body});
    if(body.start){markStart();return await new Promise(r=>resolveStart=r);}
    return {active:false};
  };
  const s=await prepareStudioPCM({...env.opts,api,isAudioWanted:()=>wanted});
  s.confirm({studioPCM:{version:2,...profile}});
  const pending=s.start('id');await started;
  wanted=false;await s.stop();resolveStart({active:true});
  assert.equal(await pending,false);
  packets(env.channel);
  assert.equal(s.active,false);assert.equal(env.gainValue(),0);
  assert(!env.states.includes(true));
  assert(env.calls.some(c=>c.body.start===false));
});
test('playout watchdog only detects confirmed buffering stall after consent, never actual digital silence or pause',()=>{
  const guard=createPlayoutProgressGuard(3000);
  const sample=(now,media,silence,running=true,authorized=true)=>guard.sample({now,running,authorized,stats:{playedPacketFrames:media,bufferedSilenceFrames:silence}});
  assert(!sample(0,0,480,true,false));
  assert(!sample(5000,0,48000,true,false));
  assert(!sample(6000,0,48000));
  assert(!sample(7000,0,96000));
  assert(!sample(8000,0,144000));
  assert(sample(9000,0,192000));
  guard.reset();
  // Silent samples still consume actual media frames.
  for(let i=0;i<8;i++)assert(!sample(i*1000,i*48000,0));
  assert(!sample(8000,7*48000,48000,false));
  assert(!sample(14000,7*48000,48000,false));
  assert(!sample(15000,7*48000,48000,true));
  assert(!sample(16000,8*48000,48000,true));
});

test('explicit long packets require v3 host echo, same exact rate, depth and frame count, old host stays legacy',async()=>{
  for(const key of AUDIO_PROFILES.filter(key=>key.endsWith('-long'))){
    const wireProfile=parseAudioProfile(key),env=fakeEnvironment({wireProfile}),s=await prepareStudioPCM(env.opts);
    assert.deepEqual(s.offer,wireProfile);
    assert.equal(await s.start('id'),false);
    assert.equal(s.confirm({studioPCM:{...wireProfile,frames:120}}),false);
    assert.equal(s.diagnostics().reason,'offer-profile-mismatch');
    assert.equal(env.calls.length,0);
    const b=fakeEnvironment({wireProfile}),z=await prepareStudioPCM(b.opts);
    assert(z.confirm({studioPCM:wireProfile}));
    assert.equal(b.calls.length,0);
    assert.equal(await z.start('id'),true);
    // A TRP2 packet must not cross the v3 lane, even with same rate/depth.
    b.channel.emit('message',{data:encodePCM({format:{rate:wireProfile.rate,bits:wireProfile.bits},sequence:0,frameStart:0n,samples:new Int32Array(PCM_SAMPLES)})});
    assert.equal(z.diagnostics().receivedPackets,0);
    for(let i=0;i<8;i++)b.channel.emit('message',{data:encodePCM({format:wireProfile,sequence:i,frameStart:BigInt(i*pcmFrames(wireProfile)),samples:new Int32Array(2*pcmFrames(wireProfile))})});
    assert.equal(z.diagnostics().receivedPackets,8);assert.equal(z.diagnostics().receivedBytes,8*984);
    assert(z.active);await z.stop();
    assert.equal(z.active,false);assert.equal(b.gainValue(),0);assert.deepEqual(b.calls.map(c=>c.body),[{start:true},{start:false}]);
  }
});
test('long-packet buffer modes retain measured duration rather than packet count, bounded storage',()=>{
  for(const key of AUDIO_PROFILES.filter(k=>k.endsWith('-long')))for(const mode of ['low','balanced','robust']){
    const f=parseAudioProfile(key), baseline=studioBufferConfig(mode), b=studioBufferConfig(mode,f);
    assert(b.target*f.frames>=baseline.target*120 && b.target*f.frames<baseline.target*120+f.frames);
    assert(b.maxTarget*f.frames>=baseline.maxTarget*120&&b.maxTarget*f.frames<baseline.maxTarget*120+f.frames);
    assert(b.capacity<=128 && !(b.capacity&(b.capacity-1)) && b.capacity>=b.maxTarget);
  }
  assert.deepEqual(studioBufferConfig('robust',parseAudioProfile('44100-16-long')),{target:20,maxTarget:28,capacity:64,adaptiveStep:2});
});
test('long-packet congestion guard uses sustained missing render frames, never digital silence/mute/pause alone',()=>{
  const g=createStudioCongestionGuard();
  const stamp=(now,media,played,buffering,clock,running=true,authorized=true)=>
    g.sample({now,running,authorized,stats:{mediaFrames:media,playedPacketFrames:played,postStartSilenceFrames:buffering,renderClockFrames:clock}});
  // 100% delivered digital silence, even at a slow network RTT.
  for(let i=0;i<=6;i++)assert(!stamp(i*1000,i*48000,i*48000,0,i*48000));
  // One short impairment does not force fallback, clean window resets.
  assert(!stamp(7000,336000,324000,0,336000));
  assert(!stamp(8000,384000,372000,0,384000));
  // Three sustained 25% missing intervals, gap frames + buffering silence.
  assert(!stamp(9000,426000,408000,6000,432000));
  assert(!stamp(10000,468000,444000,12000,480000));
  assert(stamp(11000,510000,480000,18000,528000));
  assert(!stamp(12000,510000,480000,18000,528000,false));
  assert(!stamp(13000,510000,480000,18000,528000,true,false));
  assert(!stamp(14000,510000,480000,18000,528000,true,true));
  assert(!stamp(18000,510000,480000,18000,528000,true,true)); // suspended scheduling
  // Counter reset on a new session cannot inherit old congestion.
  assert(!stamp(19000,0,0,0,0));
});

test('sustained actual playout impairment on v3 stops authorized capture and restores only current Opus intent',async()=>{
  let now=0;
  const wireProfile=parseAudioProfile('44100-16-long'),env=fakeEnvironment({wireProfile}),s=await prepareStudioPCM({...env.opts,clock:()=>now});
  assert(s.confirm({studioPCM:wireProfile}));await s.start('id');
  for(let i=0;i<8;i++)env.channel.emit('message',{data:encodePCM({format:wireProfile,sequence:i,frameStart:BigInt(i*240),samples:new Int32Array(480)})});
  assert(s.active);
  for(let i=0;i<4;i++){
    now=i*1000;
    env.emitStats({mediaFrames:42000*i,playedPacketFrames:36000*i,postStartSilenceFrames:6000*i,renderClockFrames:48000*i,bufferedSilenceFrames:6000*i});
    if(i<3)assert(s.active);
  }
  assert(!s.active);assert.equal(env.gainValue(),0);assert.equal(s.diagnostics().reason,'pcm-sustained-media-loss');
  await Promise.resolve();await Promise.resolve();
  assert.deepEqual(env.calls.map(c=>c.body),[{start:true},{start:false}]);
  assert.equal(await s.start('id'),false);assert.equal(s.diagnostics().stage,'fallback');
  assert.deepEqual(env.states,[true,false]); // only active once; no restart
});
