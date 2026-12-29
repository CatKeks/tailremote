import test from 'node:test';
import assert from 'node:assert/strict';
import {normalizeStudioConcealment, chooseStudioPCM, prepareStudioPCM, inspectStudioPCM, studioPCMNeedsNewOffer, applyAudioLanePolicy, createPlayoutProgressGuard, normalizeAudioProfile, effectiveAudioProfile, AUDIO_PROFILES,parseAudioProfile,studioBufferConfig,createStudioCongestionGuard,createStudioPCMStartIntent,confirmStudioRetirement,createStudioRetirementGuard,waitStudioHostReady,studioActualAudio,studioReasonText} from '../web/studio-pcm-session.js';
import {encodePCM, PCM_SAMPLES,pcmFrames} from '../web/pcm-audio-wire.js';
import {StudioPCMPlayout} from '../web/studio-pcm-playout-worklet.js';
import {formatStudioSourceDiagnostics} from '../web/panel-stream.js';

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
  let gainNode=null,worklet=null,resumeCalls=0,closeCalls=0;
  const contexts=[];
  const channel={
    readyState:'open',bufferedAmount:0,binaryType:'',
    addEventListener(n,fn){if(!events.has(n))events.set(n,new Set());events.get(n).add(fn);},
    removeEventListener(n,fn){events.get(n)?.delete(fn);},
    emit(n,e){for(const fn of [...(events.get(n)??[])])fn(e);},
    close(){this.readyState='closed';this.emit('close',{});},
  };
  const pc={connectionState:'connected',createDataChannel(label,opts){assert.equal(label,wireProfile.version===3?'studio-pcm-v3':'studio-pcm-v2');assert.deepEqual(opts,{ordered:false,maxRetransmits:0});return channel;}};
  class Ctx {
    constructor(opts){this.sampleRate=opts.sampleRate;this.state='suspended';contexts.push(this);this.audioWorklet={addModule:async p=>assert.equal(p,'/studio-pcm-playout-worklet.js')};}
    createGain(){return gainNode={gain:{value:1},connect(){},disconnect(){}};}
    async resume(){resumeCalls++;this.state='running';}
    async close(){closeCalls++;this.state='closed';}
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
  return {pc,channel,calls,states,fallback,posted,diagnostics,contexts,resumeCalls:()=>resumeCalls,closeCalls:()=>closeCalls,gainAtTransition,gainValue:()=>gainNode.gain.value,
    emitConcealment:mode=>worklet.port.onmessage?.({data:{type:'concealment',mode}}),
    emitStats:stats=>worklet.port.onmessage?.({data:{type:'stats',stats}}),opts:{pc,profile:wireProfile,api,
    onActive:v=>{states.push(v);gainAtTransition.push(gainNode.gain.value);},onFallback:r=>fallback.push(r),onDiagnostic:d=>diagnostics.push(d),AudioContextClass:Ctx,WorkletNodeClass:Node,gestureCheck:()=>true}};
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
  assert.deepEqual(env.fallback,[{stopFailed:true,reason:'stop-unconfirmed',interrupted:false}]);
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
  assert.equal(s.diagnostics().interrupted,true);
  assert.equal(studioActualAudio({wanted:true,opusEnabled:true,pcmRequested:true,interrupted:true,stage:'fallback'}),'Opus (PCM interrupted)');
  await Promise.resolve();await Promise.resolve();
  assert.deepEqual(env.calls.map(c=>c.body),[{start:true},{start:false}]);
  assert.equal(await s.start('id'),false);assert.equal(s.diagnostics().stage,'fallback');
  assert.deepEqual(env.states,[true,false]); // only active once; no restart
});


const longProfile=parseAudioProfile('44100-16-long');
function reserve(env,options={}){
  return createStudioPCMStartIntent(env.opts.profile,{},{
    AudioContextClass:env.opts.AudioContextClass,gestureCheck:()=>true,...options
  });
}
function sendProfile(env,format,n=8){
  for(let i=0;i<n;i++)env.channel.emit('message',{data:encodePCM({
    format,sequence:i,frameStart:BigInt(i*pcmFrames(format)),samples:new Int32Array(2*pcmFrames(format))
  })});
}

test('manual fresh-session retry reserves/resumes within one gesture, consumes once only after exact offer and connected peer',async()=>{
  for(const format of [profile,longProfile]){
    const env=fakeEnvironment({wireProfile:format});
    env.pc.connectionState='connecting';
    assert.equal(createStudioPCMStartIntent(format,{},{
      AudioContextClass:env.opts.AudioContextClass,gestureCheck:()=>false
    }),null);
    assert.equal(env.contexts.length,0);
    const intent=reserve(env);
    assert(intent);assert.equal(env.resumeCalls(),1);assert.equal(env.contexts[0].state,'running');
    const s=await prepareStudioPCM({...env.opts,startIntent:intent,gestureCheck:()=>false});
    assert(s);assert.equal(env.contexts.length,1);assert(s.hasPendingStart);
    assert.equal(await s.startAuthorized('new-session'),false);assert.equal(env.calls.length,0);
    assert(s.confirm({studioPCM:s.offer}));assert.equal(s.diagnostics().stage,'waiting-connection');
    assert.equal(await s.startAuthorized('new-session'),false);assert.equal(env.calls.length,0);
    env.pc.connectionState='connected';
    const a=s.startAuthorized('new-session'),b=s.startAuthorized('new-session');
    assert(await a);assert.equal(await b,false);assert.equal(env.resumeCalls(),1);
    assert.deepEqual(env.calls.map(c=>c.body),[{start:true}]);assert.equal(env.calls[0].path,'/api/sessions/new-session/studio');
    assert(!s.hasPendingStart);sendProfile(env,format);assert(s.active);
    await s.stop();assert.equal(env.gainValue(),0);assert.equal(env.channel.readyState,'closed');
    assert.equal(await s.startAuthorized('new-session'),false);
    assert.equal(await intent.claim(format),null); // transferred context/gesture cannot be reused
  }
});

test('gesture is profile-bound, cancelled/owner-denied and mismatched acknowledgements never start host audio',async()=>{
  const denied=fakeEnvironment({wireProfile:longProfile}),deniedPermit=reserve(denied);
  assert(!chooseStudioPCM({host:{platform:'windows'},audio:true,audioProfile:'44100-16-long',secureContext:true}));
  deniedPermit.cancel();assert.equal(denied.contexts[0].state,'closed');assert.equal(await deniedPermit.claim(longProfile),null);
  const mismatch=fakeEnvironment({wireProfile:longProfile}),other=reserve(mismatch);
  assert.equal(await other.claim(profile),null);assert.equal(mismatch.contexts[0].state,'closed');
  const env=fakeEnvironment({wireProfile:longProfile}),permit=reserve(env);
  const s=await prepareStudioPCM({...env.opts,startIntent:permit,gestureCheck:()=>false});
  assert.equal(s.confirm({studioPCM:{...s.offer,frames:120}}),false);
  assert.equal(await s.startAuthorized('wrong'),false);
  assert.equal(env.channel.readyState,'closed');assert.equal(env.contexts[0].state,'closed');assert.equal(env.calls.length,0);
});

test('expired or suspended gesture cannot ask the host to capture, later real Start can resume the same connection',async()=>{
  let now=0,gesture=false;
  const env=fakeEnvironment({wireProfile:longProfile}),permit=reserve(env,{clock:()=>now,ttlMs:1000});
  const s=await prepareStudioPCM({...env.opts,startIntent:permit,clock:()=>now,gestureCheck:()=>gesture});
  assert(s.confirm({studioPCM:s.offer}));now=1001;
  assert.equal(await s.startAuthorized('new'),false);assert.equal(s.diagnostics().reason,'start-gesture-expired');
  assert.equal(s.diagnostics().stage,'waiting-gesture');assert.equal(env.calls.length,0);
  assert.equal(await s.start('new'),false);gesture=true;
  assert(await s.start('new'));assert.equal(env.resumeCalls(),2);await s.stop();
  const suspended=fakeEnvironment({wireProfile:longProfile}),p=reserve(suspended);
  const z=await prepareStudioPCM({...suspended.opts,startIntent:p});
  z.confirm({studioPCM:z.offer});suspended.contexts[0].state='suspended';
  assert.equal(await z.startAuthorized('new'),false);assert.equal(suspended.calls.length,0);
  await z.retire();
});

test('sound mute or connection loss revokes pending permit; generic reconnect never starts PCM automatically',async()=>{
  let wanted=true;
  const muted=fakeEnvironment({wireProfile:longProfile}),p=reserve(muted);
  muted.pc.connectionState='connecting';
  const s=await prepareStudioPCM({...muted.opts,startIntent:p,isAudioWanted:()=>wanted});
  s.confirm({studioPCM:s.offer});wanted=false;await s.stop();
  muted.pc.connectionState='connected';assert.equal(await s.startAuthorized('muted'),false);
  assert.equal(muted.channel.readyState,'closed');assert.equal(muted.calls.length,0);
  const lost=fakeEnvironment({wireProfile:longProfile}),q=reserve(lost);
  lost.pc.connectionState='connecting';
  const z=await prepareStudioPCM({...lost.opts,startIntent:q,gestureCheck:()=>false});
  z.confirm({studioPCM:z.offer});await z.connectionLost();lost.pc.connectionState='connected';
  assert.equal(await z.startAuthorized('lost'),false);assert.equal(z.diagnostics().reason,'connection-lost');assert.equal(lost.calls.length,0);
  await z.retire();
  const fresh=fakeEnvironment({wireProfile:longProfile});
  const regular=await prepareStudioPCM({...fresh.opts,gestureCheck:()=>false});
  regular.confirm({studioPCM:regular.offer});
  assert.equal(regular.hasPendingStart,false);assert.equal(await regular.startAuthorized('no-gesture'),false);
  assert.equal(await regular.start('no-gesture'),false);assert.equal(fresh.calls.length,0);await regular.retire();
});

test('late native retry acknowledgement after connection loss stops only old capture; no stale gain or restart',async()=>{
  const old=fakeEnvironment({wireProfile:longProfile}),p=reserve(old);
  let resolveStart, mark;
  const started=new Promise(resolve=>mark=resolve);
  const api=async(path,method,body)=>{
    old.calls.push({path,method,body});
    if(body.start){mark();return new Promise(resolve=>resolveStart=resolve);}
    return {active:false};
  };
  const s=await prepareStudioPCM({...old.opts,startIntent:p,api});
  s.confirm({studioPCM:s.offer});
  const pending=s.startAuthorized('old');await started;
  old.pc.connectionState='disconnected';await s.connectionLost();
  assert.equal(old.channel.readyState,'closed');assert.equal(old.gainValue(),0);
  const fresh=fakeEnvironment({wireProfile:longProfile}),q=reserve(fresh);
  const z=await prepareStudioPCM({...fresh.opts,startIntent:q});
  z.confirm({studioPCM:z.offer});assert(await z.startAuthorized('fresh'));sendProfile(fresh,longProfile);
  resolveStart({active:true});assert.equal(await pending,false);
  sendProfile(old,longProfile);assert(!s.active);assert(z.active);assert.equal(fresh.gainValue(),1);
  assert(old.calls.every(c=>c.path==='/api/sessions/old/studio'));
  assert.equal(old.calls.filter(c=>c.body.start===true).length,1);
  assert.equal(fresh.calls.filter(c=>c.body.start===true).length,1);
  await z.stop();
});

test('retry waits for exact old-session retirement; scoped 404 permits, denied or timeout does not',async()=>{
  const calls=[];
  assert(await confirmStudioRetirement({id:'an/id',request:async(...a)=>{calls.push(a);return {};} }));
  assert.equal(calls[0][0],'/api/sessions/an%2Fid');assert.equal(calls[0][1],'DELETE');
  assert(await confirmStudioRetirement({id:'old',request:async()=>{throw Object.assign(new Error('gone'),{status:404});}}));
  assert.equal(await confirmStudioRetirement({id:'old',request:async()=>{throw Object.assign(new Error('denied'),{status:403});}}),false);
  let signal;
  assert.equal(await confirmStudioRetirement({id:'old',timeoutMs:10,request:(_p,_m,_b,o)=>{signal=o.signal;return new Promise(()=>{});}}),false);
  assert(signal.aborted);
  assert.equal(await confirmStudioRetirement({id:'',request:()=>{throw Error('must not call');}}),false);
});

test('requested/actual status explicitly describes Opus interruption but never infers relay from media gap',()=>{
  assert.equal(studioActualAudio({wanted:true,opusEnabled:true,pcmRequested:true,stage:'fallback',interrupted:true}),'Opus (PCM interrupted)');
  assert.equal(studioActualAudio({wanted:true,opusEnabled:true,pcmRequested:true,stage:'fallback'}),'Opus (PCM unavailable)');
  assert.equal(studioActualAudio({wanted:true,opusEnabled:true,videoMuted:true,pcmRequested:true,interrupted:true}),'Opus muted by browser');
  assert.equal(studioActualAudio({wanted:false,pcmActive:true,opusEnabled:true}),'Sound off');
  assert.equal(studioActualAudio({wanted:true,pcmActive:true,pcmRequested:true}),'PCM active');
  assert(studioReasonText('pcm-sustained-media-loss').includes('missing PCM audio'));
  assert(!studioReasonText('pcm-sustained-media-loss').toLowerCase().includes('relay'));
  assert(!studioReasonText('untrusted secret').includes('secret'));
});


test('retry can await one settled old capture stop, including concurrent retirement and delayed failure',async()=>{
  const env=fakeEnvironment();
  let resolveStop,markStop;
  const stopping=new Promise(r=>markStop=r);
  const api=async(path,method,body)=>{
    env.calls.push({path,method,body});
    if(body.start)return {active:true};
    markStop();return new Promise(r=>resolveStop=r);
  };
  const s=await prepareStudioPCM({...env.opts,api});
  s.confirm({studioPCM:s.offer});assert(await s.start('old'));packets(env.channel);assert(s.active);
  const disposal=s.connectionLost();await stopping;
  let settled=false;const cleanup=s.whenStopped().then(r=>{settled=true;return r;});
  const duplicate=s.retire();
  await Promise.resolve();assert(!settled);assert.equal(env.gainValue(),0);assert.equal(env.channel.readyState,'closed');
  assert.equal(env.calls.filter(c=>c.body.start===false).length,1);
  resolveStop({active:false});
  assert.deepEqual(await cleanup,{stopFailed:false});
  await disposal;await duplicate;assert(settled);
  assert.equal(env.calls.filter(c=>c.body.start===false).length,1);
});


test('retirement ledger blocks new capture across stale generations until exact old id DELETE is proven',async()=>{
  let finish,attempts=0;
  const calls=[];
  const gate=createStudioRetirementGuard(async(path,method)=>{
    calls.push({path,method});attempts++;
    if(attempts===1)return new Promise((resolve,reject)=>finish=()=>reject(Object.assign(new Error('denied'),{status:403})));
    if(attempts===2)throw Object.assign(new Error('already retired'),{status:404});
    return {};
  });
  const first=gate.track('old/session',true);
  assert(gate.blocked);
  assert.equal(gate.track('old/session',true),first);
  const concurrent=gate.confirmAll();finish();
  assert.equal(await first,false);assert.equal(await concurrent,false);assert(gate.blocked);assert.equal(attempts,1);
  // A new generic association must still be treated as suppressed even
  // though the previous UI generation is gone.
  assert(!chooseStudioPCM({host:longHost,audio:true,audioProfile:'44100-16-long',secureContext:true,suppressed:gate.blocked}));
  assert(await gate.confirmAll());assert(!gate.blocked);
  assert(calls.every(c=>c.path==='/api/sessions/old%2Fsession'&&c.method==='DELETE'));
  gate.track('older',false);gate.track('another',false);
  assert(gate.blocked);assert(await gate.confirmAll());assert(!gate.blocked);
  assert.deepEqual(calls.slice(-2).map(c=>c.path),['/api/sessions/older','/api/sessions/another']);
});

test('native ready status precedes the single Start POST even when browser channel reports open optimistically',async()=>{
  const env=fakeEnvironment({wireProfile:longProfile}),permit=reserve(env);
  let probes=0;
  const api=async(path,method,body)=>{
    env.calls.push({path,method,body});
    if(method==='GET')return {studioPCM:{...longProfile,txReady:++probes>=2,revoked:false}};
    assert(probes>=2,'capture attempted before native DCEP was ready');
    return {active:body.start};
  };
  const s=await prepareStudioPCM({...env.opts,startIntent:permit,api,verifyHostReady:true});
  s.confirm({studioPCM:s.offer});assert(await s.startAuthorized('fresh'));
  assert.equal(env.resumeCalls(),1);
  assert.deepEqual(env.calls.map(c=>c.method),['GET','GET','POST']);
  assert.deepEqual(env.calls.at(-1).body,{start:true});
  assert.equal(await s.startAuthorized('fresh'),false);
  await s.stop();
});

test('readiness rejects revoked, mismatched and denied native lanes without a capture attempt',async()=>{
  for(const lane of [{...longProfile,txReady:true,revoked:true},
    {...longProfile,frames:120,txReady:true,revoked:false}]){
    const env=fakeEnvironment({wireProfile:longProfile}),permit=reserve(env);
    const api=async(path,method,body)=>{env.calls.push({path,method,body});return {studioPCM:lane};};
    const s=await prepareStudioPCM({...env.opts,startIntent:permit,api,verifyHostReady:true});
    s.confirm({studioPCM:s.offer});assert.equal(await s.startAuthorized('fresh'),false);
    assert.deepEqual(env.calls.map(c=>c.method),['GET']);assert.equal(s.diagnostics().reason,'host-channel-not-ready');
  }
  assert.equal(await waitStudioHostReady({id:'stale',profile:longProfile,request:async()=>{throw Object.assign(new Error('denied'),{status:403});}}),false);
  let probes=0;
  assert.equal(await waitStudioHostReady({id:'lost',profile:longProfile,request:async()=>{probes++;return {studioPCM:{...longProfile,txReady:false,revoked:false}};},
    allowed:()=>probes===0,pollMs:1}),false);
  assert.equal(probes,1);
});

test('unresolved old capture blocks even a locally authorized connected new lane',async()=>{
  let clear=false;
  const env=fakeEnvironment({wireProfile:longProfile});
  const s=await prepareStudioPCM({...env.opts,isCaptureAuthorized:()=>clear});
  s.confirm({studioPCM:s.offer});assert.equal(await s.start('fresh'),false);assert.equal(env.calls.length,0);
  clear=true;assert(await s.start('fresh'));assert.equal(env.calls.filter(c=>c.body.start===true).length,1);await s.stop();
});


test('advanced host source diagnostics distinguish absent telemetry, device silence, timed idle frames and exact failures',()=>{
  assert.equal(formatStudioSourceDiagnostics(undefined),'');
  assert.equal(formatStudioSourceDiagnostics({queued:12,handed:12}),'');
  assert.equal(formatStudioSourceDiagnostics({
    sourceIdle:true,sourceFrames:0,sourceSilentFrames:0,idleGeneratedFrames:44100,sourceBuffers:0,sourceDiscontinuities:0,
    sourceFailure:'',endpointId:'private-output',samples:[123,456],
  }),'Idle render: generated digital silence (no native buffers) · source frames 0 · silent source frames 0 · idle-generated frames 44100 · source buffers 0 · source discontinuities 0');
  assert.equal(formatStudioSourceDiagnostics({sourceIdle:false,sourceFrames:48000,sourceSilentFrames:960,
    idleGeneratedFrames:0,sourceBuffers:50,sourceDiscontinuities:1,sourceFailure:'capture-discontinuity'}),
    'source last active · source frames 48000 · silent source frames 960 · idle-generated frames 0 · source buffers 50 · source discontinuities 1 · source failure: capture discontinuity');
  for(const [code,label] of [['capture-init-failed','capture initialization failed'],['capture-endpoint-changed','capture endpoint changed'],
    ['capture-endpoint-unavailable','capture endpoint unavailable'],['capture-device-error','capture device error'],
    ['idle-clock-stalled','idle sample clock stalled'],['capture-source-mismatch','capture source mismatch'],
    ['capture-invalid-samples','capture invalid samples']])
    assert.equal(formatStudioSourceDiagnostics({sourceFailure:code}),'source failure: '+label);
  for(const bad of ['private endpoint C:', 'constructor', '__proto__'])
    assert.equal(formatStudioSourceDiagnostics({sourceIdle:'true',sourceFrames:-1,sourceSilentFrames:NaN,
      idleGeneratedFrames:1.5,sourceBuffers:Infinity,sourceDiscontinuities:'12',sourceFailure:bad}), '');
});

// Exercise the production session's real 250ms watchdog without sleeping;
// top-level Node tests in this file run sequentially, and the override is
// restored in finally. AudioContext/RTC stay synthetic, but actual PCM wire
// decoding and the production playout ring/render code are used.
async function withManualStudioWatchdogs(run){
  const set=globalThis.setInterval,clear=globalThis.clearInterval,watchdogs=new Map();
  globalThis.setInterval=(fn,ms,...args)=>{
    if(ms!==250)return set(fn,ms,...args);
    const token={};watchdogs.set(token,()=>fn(...args));return token;
  };
  globalThis.clearInterval=token=>{
    if(watchdogs.has(token))watchdogs.delete(token);
    else clear(token);
  };
  try{await run(()=>{for(const fn of [...watchdogs.values()])fn();});}
  finally{globalThis.setInterval=set;globalThis.clearInterval=clear;assert.equal(watchdogs.size,0,'Studio watchdog was not retired');}
}

// Use the actual StudioPCMPlayout, not the mock worklet's packet-count
// shortcut. Emulate only the MessagePort/AudioWorklet transport.
function realPlayoutNode(){
  let playout;
  class PlayoutNode{
    constructor(ctx,name,options){
      assert.equal(name,'studio-pcm-playout');
      playout=new StudioPCMPlayout({...options.processorOptions,renderRate:ctx.sampleRate});
      let primed=false;
      this.port={postMessage:m=>{
        if(m.type==='packet'){
          if(playout.push(m.packet)&&playout.started&&!primed){
            primed=true;this.port.onmessage?.({data:{type:'primed'}});
          }
        }else if(m.type==='stats')
          this.port.onmessage?.({data:{type:'stats',stats:playout.snapshotStats()}});
        else if(m.type==='stop')playout.stop();
      }};
    }
    connect(){}disconnect(){}
  }
  return {Node:PlayoutNode,render:(left,right)=>playout.render(left,right),target:()=>playout.target};
}

test('retired owner-local output, fresh explicit retry and continuous exact zero PCM stay active; true packet starvation falls back',async()=>{
  await withManualStudioWatchdogs(async tick=>{
    let now=0,oldSession=null,newSession=null;
    const deletes=[];
    const gate=createStudioRetirementGuard(async(path,method)=>{
      deletes.push({path,method});
      if(deletes.length===1)throw Object.assign(new Error('unconfirmed retirement'),{status:403});
      throw Object.assign(new Error('retired by local owner'),{status:404});
    });
    try{
      // The local owner changes render endpoint, retiring this exact old
      // host association. An already-deleted old stop may return 404, but
      // only the scoped DELETE proof can clear the retirement ledger.
      const old=fakeEnvironment({wireProfile:longProfile});
      const oldApi=async(path,method,body)=>{
        old.calls.push({path,method,body});
        if(body.start)return {active:true};
        throw Object.assign(new Error('old host session already absent'),{status:404});
      };
      oldSession=await prepareStudioPCM({...old.opts,api:oldApi,clock:()=>now});
      assert(oldSession.confirm({studioPCM:oldSession.offer}));
      assert(await oldSession.start('endpoint/old'));
      sendProfile(old,longProfile);assert(oldSession.active);
      assert(oldSession.mayHaveCapture);
      gate.track('endpoint/old',false);
      await oldSession.retire();assert.equal(oldSession.active,false);assert.equal(old.gainValue(),0);
      assert.equal((await oldSession.whenStopped()).stopFailed,true);
      assert(gate.blocked);
      const selection={host:longHost,audio:true,audioProfile:'44100-16-long',secureContext:true};
      assert.equal(chooseStudioPCM({...selection,suppressed:gate.blocked}),null);
      assert.equal(await gate.confirmAll(),false);assert(gate.blocked);
      assert(await gate.confirmAll());assert(!gate.blocked);
      assert.deepEqual(deletes,[{path:'/api/sessions/endpoint%2Fold',method:'DELETE'},
        {path:'/api/sessions/endpoint%2Fold',method:'DELETE'}]);

      // Owner deny after endpoint switch cannot start a context/host capture
      // from stale authorization. Reserved intent is discarded silently.
      const denied=fakeEnvironment({wireProfile:longProfile}),deniedPermit=reserve(denied,{clock:()=>now});
      assert.equal(chooseStudioPCM({...selection,host:{platform:'windows'}}),null);
      deniedPermit.cancel();assert.equal(denied.contexts[0].state,'closed');assert.equal(denied.calls.length,0);

      const fresh=fakeEnvironment({wireProfile:longProfile}),intent=reserve(fresh,{clock:()=>now});
      const renderer=realPlayoutNode();
      newSession=await prepareStudioPCM({...fresh.opts,WorkletNodeClass:renderer.Node,startIntent:intent,
        clock:()=>now,isCaptureAuthorized:()=>!gate.blocked,bufferMode:'balanced'});
      assert(newSession.confirm({studioPCM:newSession.offer}));
      assert(await newSession.startAuthorized('endpoint/new'));assert.equal(fresh.resumeCalls(),1);
      const frames=pcmFrames(longProfile),left=new Float32Array(frames),right=new Float32Array(frames);
      let sequence=0,rendered=0,nextTick=250;
      function emit(value=0){
        const samples=new Int32Array(frames*2);
        if(value)samples.fill(value);
        const i=sequence++;
        fresh.channel.emit('message',{data:encodePCM({format:longProfile,sequence:i,frameStart:BigInt(i)*BigInt(frames),samples})});
      }
      function renderUntil(ms,value=0,send=true){
        while(now<ms&&newSession.active){
          if(send)emit(value);
          renderer.render(left,right);rendered+=frames;now=rendered*1000/longProfile.rate;
          if(now>=nextTick){nextTick+=250;tick();}
        }
      }
      // Exact real playout target; no nonzero sample is needed to prime.
      assert.equal(renderer.target(),12);
      for(let i=0;i<renderer.target()-1;i++)emit();
      assert.equal(newSession.active,false);
      emit();assert(newSession.active);
      assert.equal(newSession.diagnostics().receivedSignalPackets,0);
      // More than both existing watchdog deadlines. Every packet and render
      // frame is valid digital silence, not a missing or stalled stream.
      renderUntil(9000);
      assert(newSession.active);assert.equal(fresh.gainValue(),1);
      const silent=newSession.diagnostics();
      assert(silent.receivedPackets>1600);assert.equal(silent.receivedSignalPackets,0);
      // Stats are sampled at most once per second; the last snapshot may
      // lag the 9s logical clock by one sampling interval.
      assert(silent.playout.accepted>1400);assert(silent.playout.playedPacketFrames>300000);
      assert.equal(silent.playout.nonzeroRenderedFrames,0);
      assert.equal(silent.playout.gaps,0);assert.equal(silent.playout.underruns,0);
      assert.equal(fresh.fallback.length,0);
      // Actual positive signed samples follow the same frame clock. No
      // restart or second gesture is needed when the DAW starts playing.
      renderUntil(11000,1234);
      assert(newSession.active);
      const audible=newSession.diagnostics();
      assert(audible.receivedSignalPackets>100);
      assert(audible.playout.nonzeroRenderedFrames>10000);
      assert.equal(audible.playout.gaps,0);assert.equal(audible.playout.underruns,0);
      assert.equal(fresh.calls.filter(c=>c.body.start===true).length,1);
      // Late old packets/channel signals cannot re-open the old lane or
      // disable/retire the newly authorized association.
      sendProfile(old,longProfile);old.channel.emit('close',{});
      assert.equal(await oldSession.start('endpoint/old'),false);
      assert.equal(oldSession.active,false);assert.equal(old.gainValue(),0);
      assert(newSession.active);assert.equal(fresh.gainValue(),1);
      assert(old.calls.every(c=>c.path==='/api/sessions/endpoint%2Fold/studio'));
      // Deliberately stop real packet traffic; render the remaining ring
      // and then silence. Existing timeout (not amplitude) must reject it.
      const last=now;
      renderUntil(last+1750,0,false);assert(newSession.active);
      renderUntil(last+2500,0,false);
      assert.equal(newSession.active,false);
      assert.equal(newSession.diagnostics().reason,'packet-timeout');
      assert.equal(newSession.diagnostics().interrupted,true);
      assert.equal(fresh.gainValue(),0);
      await newSession.whenStopped();
      assert.deepEqual(fresh.calls.map(c=>c.body),[{start:true},{start:false}]);
      assert(fresh.calls.every(c=>c.path==='/api/sessions/endpoint%2Fnew/studio'));
      assert.deepEqual(fresh.states,[true,false]);
      assert.equal(await newSession.startAuthorized('endpoint/new'),false);
    }finally{
      await oldSession?.retire();await newSession?.retire();
    }
  });
});

test('concealment choice is local only, default strict, acknowledged, and does not authorize or change audio lane',async()=>{
  for(const value of [null,undefined,'bad',42])assert.equal(normalizeStudioConcealment(value),'strict');
  const env=fakeEnvironment(),s=await prepareStudioPCM(env.opts);
  assert.equal(s.diagnostics().concealmentMode,'strict');
  assert.equal(s.setConcealment('bad'),false);
  assert.equal(s.setConcealment('comfort'),true);
  assert.deepEqual(env.posted.at(-1),{type:'concealment',mode:'comfort'});
  assert.equal(s.diagnostics().concealmentRequested,'comfort');
  assert.equal(s.diagnostics().concealmentMode,'strict');
  env.emitConcealment('comfort');assert.equal(s.diagnostics().concealmentMode,'comfort');
  env.emitConcealment('untrusted');assert.equal(s.diagnostics().concealmentMode,'comfort');
  assert.equal(env.calls.length,0);assert.equal(env.gainValue(),0);assert.equal(env.resumeCalls(),0);
  assert(s.confirm({studioPCM:{version:2,...profile}}));
  assert.equal(await s.start('id'),true);packets(env.channel);
  assert.equal(s.active,true);assert.equal(env.gainValue(),1);
  assert.equal(s.setConcealment('strict'),true);env.emitConcealment('strict');
  assert.equal(s.diagnostics().concealmentMode,'strict');assert.equal(env.gainValue(),1);assert.equal(env.calls.length,1);
  await s.stop();assert.equal(env.gainValue(),0);
  assert.equal(s.setConcealment('comfort'),false);env.emitConcealment('comfort');
  assert.equal(s.diagnostics().concealmentMode,'strict');assert.deepEqual(env.calls.map(c=>c.body),[{start:true},{start:false}]);
});
