// Gated Windows/Mac output-only Studio PCM viewer path. Production default is
// existing Opus. No microphone/source selection or capture is done here.
import {PCM_VERSION, PCM_LONG_VERSION, PCM_FRAMES, isPCMFormat, samePCMFormat, packetBytes, pcmFrames, pcmFormat, pcmWireVersion} from './pcm-audio-wire.js';
import {openStudioPCMChannel} from './studio-pcm-channel.js';

// Only fixed reason codes and validated numeric profiles go to diagnostics.
// Never expose raw URL queries, SDP, tokens, endpoint identities or error text.
export const AUDIO_PROFILES=Object.freeze(['opus','44100-16','44100-24','48000-16','48000-24',
  '44100-16-long','44100-24-long','48000-16-long','48000-24-long']);
// Fixed receive-window memory; the target may grow only during sustained
// underrun/rebuffering, never from RTT alone nor from arbitrary packet input.
// Baseline targets are in 120-frame units. Long profiles preserve time in ms.
export const STUDIO_BUFFER_MODES=Object.freeze({
  low:Object.freeze({target:8,maxTarget:24,capacity:64,adaptiveStep:4}),
  balanced:Object.freeze({target:24,maxTarget:40,capacity:128,adaptiveStep:4}),
  robust:Object.freeze({target:40,maxTarget:56,capacity:128,adaptiveStep:4}),
});
export function normalizeStudioConcealment(value) {return value==='comfort'?'comfort':'strict';}
export function normalizeStudioBufferMode(value) {
  return typeof value==='string' && Object.hasOwn(STUDIO_BUFFER_MODES,value)?value:'balanced';
}
export function studioBufferConfig(value,format=null) {
  const base=STUDIO_BUFFER_MODES[normalizeStudioBufferMode(value)];
  if(!isPCMFormat(format)||pcmWireVersion(format)===PCM_VERSION)return base;
  // Preserve user-selected buffer TIME, not number of packets. Ring remains
  // a power of two and no larger than the original hard 128-slot limit.
  const scale=PCM_FRAMES/pcmFrames(format);
  return Object.freeze({target:Math.ceil(base.target*scale),maxTarget:Math.ceil(base.maxTarget*scale),
    capacity:2**Math.ceil(Math.log2(base.capacity*scale)),adaptiveStep:Math.ceil(base.adaptiveStep*scale)});
}
export function normalizeAudioProfile(profile) {
  return AUDIO_PROFILES.includes(profile)?profile:null;
}
export function effectiveAudioProfile({search, audioProfile}={}) {
  const saved=normalizeAudioProfile(audioProfile);
  if(saved)return saved;
  const query=new URLSearchParams(search ?? '').get('studioPCM');
  return normalizeAudioProfile(query) || 'opus';
}
export function parseAudioProfile(text) {
  const match=/^(44100|48000)-(16|24)(-long)?$/.exec(text ?? '');
  if(!match)return null;
  const rate=Number(match[1]),bits=Number(match[2]);
  return match[3]?{version:PCM_LONG_VERSION,rate,bits,frames:bits===16?240:160}:{rate,bits};
}
export function audioProfileLabel(profile) {
  if(!isPCMFormat(profile))return 'PCM';
  const longer=pcmWireVersion(profile)===PCM_LONG_VERSION;
  return `PCM ${profile.rate/1000} kHz / ${profile.bits}-bit${longer?' · long packets':''}`;
}
export function inspectStudioPCM({host, audio, search, audioProfile, secureContext, suppressed=false}) {
  const saved=normalizeAudioProfile(audioProfile);
  const text = saved==='opus'?null:saved ?? new URLSearchParams(search ?? '').get('studioPCM');
  const requested=parseAudioProfile(text);
  let stage = 'blocked', reason = '';
  if (text === null) { stage = 'opus'; reason = 'not-requested'; }
  else if (!requested) reason = 'invalid-profile';
  else if (suppressed) { stage = 'fallback'; reason = 'stop-unconfirmed'; }
  else if (secureContext !== true) reason = 'insecure-origin';
  else if (audio !== true) reason = 'audio-disabled';
  else if (host?.platform !== 'windows' && host?.platform !== 'macos') reason = 'unsupported-host';
  else if (host.studioPCMVersion !== PCM_VERSION) reason = 'host-not-enabled';
  else if (pcmWireVersion(requested)===PCM_LONG_VERSION && (host.platform!=='windows'||host.studioPCMLongVersion!==PCM_LONG_VERSION)) reason='long-profile-unsupported';
  else if (host.platform === 'macos' &&
      (!Array.isArray(host.studioPCMRates) || !host.studioPCMRates.includes(requested.rate))) reason = 'rate-unsupported';
  else stage = 'preparing';
  return {requested, selected:null, stage, reason, receivedPackets:0, receivedBytes:0, playout:null};
}
export function chooseStudioPCM(options) {
  const status = inspectStudioPCM(options);
  return status.stage === 'preparing' ? status.requested : null;
}
// If an explicit PCM preference was blocked only because Sound was muted,
// turning it back on requires a new offer. Legacy /audio renegotiation cannot
// add the isolated Studio lane. Never reconnect for ordinary Opus or after an
// automatic fallback/rejection; the next session still requires a gesture.
export function studioPCMNeedsNewOffer({status,...options}) {
  const reenable=(status?.stage==='blocked'&&status.reason==='audio-disabled') ||
    (status?.stage==='stopped'&&status.reason==='stopped-by-viewer');
  return reenable && chooseStudioPCM({...options,audio:true})!==null;
}
// A single explicit intent determines both lanes. The video element and its
// Opus audio tracks are independently muted, so a late fallback can't briefly
// re-enable sound after the viewer has muted or retired a session.
export function applyAudioLanePolicy({video,tracks,audioWanted,pcmActive,autoplayBlocked=false}) {
  const opus=audioWanted===true && pcmActive!==true;
  for(const track of tracks ?? []) track.enabled=opus;
  if(video) video.muted=!opus || autoplayBlocked===true;
  return {opus,pcm:audioWanted===true&&pcmActive===true};
}

// Stalled-media detection uses actual consumed packet frames (including
// digital silence) and observed buffering silence, not signal amplitude or
// merely arrival of network packets. Reset on pause, lack of consent, resume,
// counter reset, or any media progress.
export function createPlayoutProgressGuard(stallMs=3000) {
  let prev=null, stalledSince=null;
  const reset=()=>{prev=null;stalledSince=null;};
  return {reset,sample({now,running,authorized,stats}) {
    const media=stats?.playedPacketFrames,silence=stats?.bufferedSilenceFrames;
    if(!running||!authorized||!Number.isFinite(now)||!Number.isSafeInteger(media)||
       !Number.isSafeInteger(silence)||media<0||silence<0){reset();return false;}
    if(!prev||media!==prev.media||silence<=prev.silence||now<prev.now)stalledSince=null;
    else if(stalledSince===null)stalledSince=prev.now;
    prev={now,media,silence};
    return stalledSince!==null&&now-stalledSince>=stallMs;
  }};
}
// The long-packet lane is an explicit experiment. No automatic quality switch
// based on RTT alone, silence amplitude, or incoming packet counts. If actual
// renderer time contains sustained missing media, return to already-present
// standard Opus rather than saturate the shared transport. Digital silence
// counts as delivered PCM; paused/unauthorized contexts reset this guard.
export function createStudioCongestionGuard({windowMs=1000, sustainedMs=3000, missingRatio=.20}={}) {
  let prev=null, impairedMs=0;
  const reset=()=>{prev=null;impairedMs=0;};
  return {reset,sample({now,running,authorized,stats}) {
    const media=stats?.mediaFrames,played=stats?.playedPacketFrames,
      buffering=stats?.postStartSilenceFrames,clock=stats?.renderClockFrames;
    if(!running||!authorized||!Number.isFinite(now)||![media,played,buffering,clock].every(v=>Number.isSafeInteger(v)&&v>=0)||
       played>media){reset();return false;}
    const current={now,media,played,buffering,clock};
    if(!prev||now<prev.now||media<prev.media||played<prev.played||buffering<prev.buffering||clock<prev.clock){reset();prev=current;return false;}
    const elapsed=now-prev.now;
    if(elapsed<windowMs)return false;
    const rendered=clock-prev.clock;
    // Ignore suspended/background scheduling and impossible/stale counters.
    if(rendered<=0||elapsed>2.5*windowMs){reset();prev=current;return false;}
    const lost=Math.max(0,media-prev.media-(played-prev.played))+buffering-prev.buffering;
    impairedMs=lost/rendered>=missingRatio?impairedMs+elapsed:0;
    prev=current;
    return impairedMs>=sustainedMs;
  }};
}
const sleep = ms => new Promise(r=>setTimeout(r,ms));
async function timeout(promise, ms) {
  let timer;
  try {
    return await Promise.race([promise,new Promise((_,reject)=>{timer=setTimeout(()=>reject(new Error('Studio timeout')),ms);})]);
  } finally { clearTimeout(timer); }
}

// Browser user activation cannot be carried across an HTTP/ICE reconnect.
// Reserve and resume a silent output-only context during the *actual* button
// gesture, then transfer a one-use, short-lived permit to the exact new
// profile/session. No host start, media device or automatic retry here.
export function studioUserGesture(event) {
  const activation=globalThis.navigator?.userActivation;
  return typeof activation?.isActive==='boolean' ? activation.isActive : event?.isTrusted===true;
}
export function createStudioPCMStartIntent(profile,event,{
  AudioContextClass=globalThis.AudioContext, gestureCheck=studioUserGesture, clock=()=>performance.now(), ttlMs=15000,
}={}) {
  if(!isPCMFormat(profile)||typeof AudioContextClass!=='function'||!gestureCheck(event))return null;
  let context,state='reserved',timer=null,ready;
  const deadline=clock()+ttlMs;
  const cancel=()=>{
    if(state==='reserved'||state==='claiming'){
      state='cancelled';clearTimeout(timer);
      try{context?.close()?.catch(()=>{});}catch{}
    }
  };
  try{
    context=new AudioContextClass({sampleRate:profile.rate});
    if(context.sampleRate!==profile.rate||!context.audioWorklet){cancel();return null;}
    // Invoke resume synchronously within this gesture. Never defer it until
    // fetch(/status), SDP answer or ICE completion.
    ready=Promise.resolve(context.resume()).then(()=>context.state==='running',()=>false);
    timer=setTimeout(cancel,ttlMs);
  }catch{cancel();return null;}
  return {
    profile:pcmFormat(profile),
    cancel,
    async claim(expected) {
      if(state!=='reserved'||!samePCMFormat(expected,profile)||clock()>=deadline){cancel();return null;}
      state='claiming';
      let resumed=false;
      try{resumed=await timeout(ready,1500);}catch{}
      if(!resumed||state!=='claiming'||clock()>=deadline||context.state!=='running'){cancel();return null;}
      state='transferred';clearTimeout(timer);
      return {
        context,deadline,
        consume(){
          if(state!=='transferred')return false;
          state='consumed';
          return clock()<deadline&&context.state==='running';
        },
        revoke(){if(state==='transferred')state='revoked';},
      };
    },
  };
}

// An old capture stop may have timed out. A subsequent explicit retry
// must establish that *that exact* authenticated session is gone. A denied
// or unavailable DELETE is not proof; a scoped 404 means it is already gone.
export async function confirmStudioRetirement({id,request,timeoutMs=2500}={}) {
  if(typeof id!=='string'||!id||typeof request!=='function')return false;
  const controller=new AbortController();
  let timer;
  try{
    await Promise.race([
      request('/api/sessions/'+encodeURIComponent(id),'DELETE',undefined,{signal:controller.signal}),
      new Promise((_,reject)=>{timer=setTimeout(()=>{controller.abort();reject(new Error('Studio retirement timeout'));},timeoutMs);}),
    ]);
    return true;
  }catch(error){return error?.status===404;}
  finally{clearTimeout(timer);}
}

// Keep every retired, potentially capturing association until its exact
// authenticated DELETE is acknowledged (or scoped 404). A late stop callback
// from an obsolete generation cannot erase/forget this proof requirement.
export function createStudioRetirementGuard(request) {
  const entries=new Map();
  const attempt=entry=>{
    if(entry.pending)return entry.pending;
    entry.pending=confirmStudioRetirement({id:entry.id,request}).catch(()=>false).then(ok=>{
      if(entries.get(entry.id)===entry){
        if(ok)entries.delete(entry.id);
        else entry.pending=null;
      }
      return ok;
    });
    return entry.pending;
  };
  return {
    get blocked(){return entries.size>0;},
    track(id,deleteNow=true){
      if(typeof id!=='string'||!id)return null;
      let entry=entries.get(id);
      if(!entry){entry={id,pending:null};entries.set(id,entry);}
      return deleteNow?attempt(entry):null;
    },
    async confirmAll(){
      await Promise.all([...entries.values()].map(attempt));
      return entries.size===0;
    },
  };
}

// Chrome's local unordered channel can report open before the remote native
// DCEP handler is ready. For hosts advertising this private session capability,
// wait for exact profile + native TX readiness before the *one* start request.
export async function waitStudioHostReady({id,profile,request,allowed=()=>true,
  clock=()=>performance.now(),timeoutMs=2500,pollMs=75}={}) {
  if(typeof id!=='string'||!id||!isPCMFormat(profile)||typeof request!=='function')return false;
  const deadline=clock()+timeoutMs;
  const limit=Math.ceil(timeoutMs/Math.max(1,pollMs))+1;
  for(let i=0;i<limit&&allowed()&&clock()<deadline;i++){
    const controller=new AbortController();
    try{
      const data=await timeout(request('/api/sessions/'+encodeURIComponent(id)+'/stats','GET',undefined,{signal:controller.signal}),
        Math.max(1,Math.min(800,deadline-clock())));
      if(!allowed())return false;
      const lane=data?.studioPCM;
      if(lane&&(lane.revoked===true||!samePCMFormat(profile,lane)))return false;
      if(lane?.txReady===true&&lane.revoked===false)return true;
    }catch(error){
      if([401,403,404].includes(error?.status))return false;
    }finally{controller.abort();}
    if(allowed()&&clock()<deadline)await sleep(pollMs);
  }
  return false;
}

export function studioReasonText(reason) {
  if(typeof reason!=='string')return '';
  const fixed={
    'pcm-sustained-media-loss':'Sustained missing PCM audio frames; using Opus.',
    'packet-timeout':'PCM packets stopped arriving; using Opus.',
    'playout-stalled':'PCM playback stalled; using Opus.',
    'pcm-prime-timeout':'PCM could not buffer enough audio; using Opus.',
    'connection-lost':'Connection interrupted; retry PCM manually.',
    'channel-closed':'PCM channel closed; using Opus.',
    'worklet-error':'PCM playback processor failed; using Opus.',
    'audio-context-closed':'Browser audio context closed; using Opus.',
    'host-capture-failed':'Host audio capture failed; using Opus.',
    'host-opt-in-off':'The host owner disabled PCM permission.',
    'host-not-enabled':'Enable “Allow Studio PCM audio” on the host, then retry.',
    'host-start-rejected':'Host refused PCM capture; check the selected audio output.',
    'offer-not-acknowledged':'Host did not agree to the PCM profile.',
    'offer-profile-mismatch':'Host returned a different PCM profile.',
    'stop-unconfirmed':'Old PCM capture stop could not be confirmed; retry needs session cleanup.',
    'start-gesture-expired':'Browser start permission expired while connecting; press Start PCM.',
    'start-gesture-unavailable':'Browser could not start audio from that gesture; try Start PCM again.',
    'retry-connecting':'Connecting the new authorized PCM session.',
    'audio-disabled':'Sound is off.',
    'stopped-by-viewer':'PCM stopped by you.',
    'long-profile-unsupported':'This host does not support long PCM packets.',
    'unsupported-host':'This host does not support Studio PCM.',
    'rate-unsupported':'This sample rate is not available on the host.',
    'insecure-origin':'PCM audio requires a secure browser origin.',
    'browser-audio-unavailable':'This browser cannot prepare Studio PCM audio.',
    'audio-context-create':'Browser audio context could not be created.',
    'audio-context-resume':'Browser audio could not resume from this click.',
    'audio-rate-or-worklet-unsupported':'Browser does not support this PCM sample rate or AudioWorklet.',
    'worklet-load':'Browser PCM playback processor could not be loaded.',
    'worklet-setup':'Browser PCM playback processor could not be prepared.',
    'channel-setup':'PCM channel could not be prepared.',
    'channel-open-timeout':'PCM data channel did not open in time.',
    'host-channel-not-ready':'The native PCM channel was not ready; using Opus.',
    'invalid-profile':'Requested PCM profile is invalid.',
  };
  if(/^host-start-rejected-[45][0-9][0-9]$/.test(reason))return fixed['host-start-rejected'];
  return fixed[reason]||'';
}
export function studioActualAudio({wanted,pcmActive,opusEnabled,videoMuted,ready,interrupted=false,pcmRequested=false,stage}={}){
  if(wanted!==true)return 'Sound off';
  if(pcmActive===true)return 'PCM active';
  if(opusEnabled===true&&videoMuted!==true){
    if(pcmRequested&&interrupted)return 'Opus (PCM interrupted)';
    if(pcmRequested&&(stage==='fallback'||stage==='blocked'))return 'Opus (PCM unavailable)';
    return 'Opus output';
  }
  if(opusEnabled===true&&videoMuted===true)return 'Opus muted by browser';
  return ready?'Awaiting audio':'Connecting…';
}

export async function prepareStudioPCM({pc, profile, api, onActive, onFallback, onDiagnostic, isAudioWanted=()=>true,
                                         bufferMode='balanced', concealment='strict', clock=()=>performance.now(), AudioContextClass=globalThis.AudioContext,
                                         WorkletNodeClass=globalThis.AudioWorkletNode, startIntent=null, gestureCheck=studioUserGesture,
                                         isCaptureAuthorized=()=>true,verifyHostReady=false} = {}) {
  const mode=normalizeStudioBufferMode(bufferMode), buffer=studioBufferConfig(mode,profile);
  const diagnostic={requested:isPCMFormat(profile)?pcmFormat(profile):null,
    bufferMode:mode,concealmentRequested:normalizeStudioConcealment(concealment),concealmentMode:normalizeStudioConcealment(concealment),
    selected:null,stage:'preparing',reason:'',interrupted:false,receivedPackets:0,receivedBytes:0,receivedSignalPackets:0,rxPeakDbfs:null,playout:null};
  const transition=(stage,reason='')=>{
    diagnostic.stage=stage; diagnostic.reason=reason;
    onDiagnostic?.({...diagnostic});
  };
  if (!isPCMFormat(profile) || typeof AudioContextClass !== 'function' ||
      typeof WorkletNodeClass !== 'function' || typeof api !== 'function') {
    startIntent?.cancel();transition('fallback','browser-audio-unavailable');
    return null;
  }
  let ctx, node, gain, adapter, startPermit=null, permitTimer=null, permitReason='';
  let everActive=false;
  let cleanupPromise=Promise.resolve({stopFailed:false});
  let confirmed=false, closed=false, starting=false, captureAttempted=false, hostStarted=false;
  let active=false, primed=false, sessionId=null, watchdog=null, lastPacket=0, lastStatsRequest=-Infinity;
  let rxPeak=0,rxMeterPackets=0;
  const progress=createPlayoutProgressGuard();
  const longPacket=pcmWireVersion(profile)===PCM_LONG_VERSION;
  const congestion=createStudioCongestionGuard();
  let primeRunningMs=0,lastWatchdog=0;
  const audioWanted=()=>isAudioWanted()===true;
  const db=x=>x>0?Math.max(-120,Math.min(0,Math.round(20*Math.log10(x)))):-120;
  const scale=profile.bits===16?32768:8388608;
  function changeActive(next) {
    next=next&&audioWanted()&&!closed;
    if(!next) {
      // Silence PCM first, then allow the current intent to select Opus.
      if(gain)gain.gain.value=0;
      if(active){active=false;onActive?.(false);}
    } else if(!active) {
      // Disable Opus first. Gain opening is the final step of the transition.
      active=true;everActive=true;diagnostic.interrupted=false;onActive?.(true);
      if(!closed&&audioWanted()&&gain)gain.gain.value=1;
      else changeActive(false);
    }
  }
  function requestStats(now=clock()) {
    if(closed||!node||now-lastStatsRequest<1000)return;
    lastStatsRequest=now;
    diagnostic.rxPeakDbfs=rxMeterPackets?db(rxPeak/scale):null;
    rxPeak=rxMeterPackets=0;
    try{node.port.postMessage({type:'stats'});}catch{}
  }
  const path = () => '/api/sessions/'+encodeURIComponent(sessionId)+'/studio';
  function clearPermit(reason='') {
    startPermit?.revoke();startPermit=null;clearTimeout(permitTimer);permitTimer=null;
    permitReason=reason;
  }
  function expirePermit(reason='start-gesture-expired') {
    if(!startPermit||closed||starting)return;
    clearPermit(reason);
    if(confirmed)transition('waiting-gesture',reason);
  }
  const canStart=id=>!closed&&confirmed&&!starting&&Boolean(id)&&pc.connectionState==='connected'&&audioWanted()&&isCaptureAuthorized()===true;
  async function dispose(notifyHost=true, fallback=false, reportStopFailure=true, reason='stopped') {
    if(closed)return cleanupPromise;
    let finishCleanup;
    cleanupPromise=new Promise(resolve=>{finishCleanup=resolve;});
    closed=true;
    if(fallback&&everActive)diagnostic.interrupted=true;
    clearPermit();startIntent?.cancel();
    transition(fallback?'fallback':'stopped',reason);
    clearInterval(watchdog);
    progress.reset();congestion.reset();
    changeActive(false);
    try { node?.port.postMessage({type:'stop'}); node?.disconnect(); gain?.disconnect(); } catch {}
    try { adapter?.close(); } catch {}
    try{ctx?.close()?.catch(()=>{});}catch{}
    let stopFailed=false;
    if(notifyHost && sessionId && captureAttempted) {
      try { await timeout(api(path(),'POST',{start:false}),2000); }
      catch { stopFailed=true; }
    }
    if(stopFailed && reportStopFailure) transition('fallback','stop-unconfirmed');
    try{
      if(fallback || (stopFailed && reportStopFailure)) onFallback?.({stopFailed,reason:diagnostic.reason,interrupted:diagnostic.interrupted});
    }finally{finishCleanup({stopFailed});}
    return cleanupPromise;
  }
  function maybeActivate() {
    if(!closed && hostStarted && primed && ctx.state === 'running' && audioWanted()) {
      changeActive(true); transition('active');
    }
  }
  let prepareFailure='audio-context-create';
  try {
    if(startIntent){
      prepareFailure='start-gesture-unavailable';
      startPermit=await startIntent.claim(profile);
      if(!startPermit)throw new Error('Studio gesture unavailable');
      ctx=startPermit.context;
      permitTimer=setTimeout(()=>expirePermit(),Math.max(0,startPermit.deadline-clock()));
    }else ctx=new AudioContextClass({sampleRate:profile.rate});
    prepareFailure='audio-rate-or-worklet-unsupported';
    if(ctx.sampleRate!==profile.rate || !ctx.audioWorklet) throw new Error('Studio rate unsupported');
    prepareFailure='worklet-load';
    await ctx.audioWorklet.addModule('/studio-pcm-playout-worklet.js');
    prepareFailure='worklet-setup';
    node=new WorkletNodeClass(ctx,'studio-pcm-playout',{
      numberOfInputs:0, numberOfOutputs:1,outputChannelCount:[2],
      processorOptions:{format:profile,authorized:true,concealment:diagnostic.concealmentRequested,...buffer},
    });
    node.port.onmessage = ({data}) => {
      if (closed) return;
      if (data?.type === 'primed') { primed=true; maybeActivate(); }
      else if(data?.type==='concealment'&&['strict','comfort'].includes(data.mode)){
        diagnostic.concealmentMode=data.mode;onDiagnostic?.({...diagnostic});
      }
      else if(data?.type==='stats') {
        const stats={};
        for(const key of ['accepted','dropped','invalidDrops','lateDrops','duplicateDrops','farDrops','gaps',
          'mediaFrames','playedPacketFrames','bufferedSilenceFrames','nonzeroRenderedFrames','underruns',
          'reanchors','skippedPackets','discardedOnReanchor','recoveryCandidates','highWater','target','queued','recoveryPending',
          'capacity','targetFloor','maxTarget','targetIncreases','preStartSilenceFrames','postStartSilenceFrames',
          'renderClockFrames','maxArrivalGapFrames','maxArrivalBurstPackets','concealedGapFrames','concealedUnderrunFrames']) {
          if(Number.isSafeInteger(data.stats?.[key])&&data.stats[key]>=0) stats[key]=data.stats[key];
        }
        for(const key of ['renderPeakDbfs','renderRmsDbfs']){
          if(Number.isInteger(data.stats?.[key])&&data.stats[key]>=-120&&data.stats[key]<=0)stats[key]=data.stats[key];
          else stats[key]=null;
        }
        diagnostic.playout=stats;
        const now=clock(),running=ctx.state==='running';
        if(progress.sample({now,running,authorized:hostStarted&&audioWanted(),stats})) void dispose(true,true,true,'playout-stalled');
        else if(longPacket&&congestion.sample({now,running,authorized:hostStarted&&active&&audioWanted(),stats}))
          void dispose(true,true,true,'pcm-sustained-media-loss');
      }
    };
    gain=ctx.createGain(); gain.gain.value=0;
    node.connect(gain); gain.connect(ctx.destination);
    prepareFailure='channel-setup';
    const caps={pcmVersion:pcmWireVersion(profile),enabled:true,formats:[profile]};
    adapter=openStudioPCMChannel(pc,{local:caps,remote:caps,preferred:profile,authorized:true,
      onPacket:p=>{
        if(closed || !confirmed || !captureAttempted || ctx.state!=='running' || !audioWanted()) return;
        let peak=0;
        for(const sample of p.samples) peak=Math.max(peak,Math.abs(sample));
        if(peak>0)diagnostic.receivedSignalPackets++;
        rxPeak=Math.max(rxPeak,peak);rxMeterPackets++;
        node.port.postMessage({type:'packet',packet:p},[p.samples.buffer]);
        diagnostic.receivedPackets++; diagnostic.receivedBytes+=packetBytes(profile);
        lastPacket=clock();
        // The worklet, not an untrusted packet count, acknowledges prebuffer.
      },
    });
    if(!adapter) throw new Error('Studio profile negotiation failed');
    adapter.channel.addEventListener('close',()=>{if(!closed) void dispose(true,true,true,'channel-closed');});
    node.onprocessorerror=()=>{if(!closed) void dispose(true,true,true,'worklet-error');};
    transition('offer-ready');
  } catch {
    // Cleanup without contacting the host: no /studio start could have occurred.
    await dispose(false,false,false,prepareFailure);
    transition('fallback',prepareFailure);
    return null;
  }

  async function beginStart(id,alreadyResumed,authorizedDeadline=Infinity) {
      if(!canStart(id))return false;
      starting=true;sessionId=id;clearPermit();
      let startFailure='audio-context-resume';
      transition('starting',startFailure);
      try {
        if(!alreadyResumed)await timeout(ctx.resume(),1500);
        if(closed || !audioWanted() || ctx.state!=='running') throw new Error('Studio audio unavailable');
        startFailure='channel-open-timeout'; transition('starting',startFailure);
        const deadline=clock()+1500;
        while(adapter.channel.readyState!=='open' && clock()<deadline && !closed) await sleep(20);
        if(closed || !audioWanted() || ctx.state!=='running' || pc.connectionState!=='connected' ||
           adapter.channel.readyState!=='open') throw new Error('Studio channel unavailable');
        if(verifyHostReady){
          startFailure='host-channel-not-ready';transition('starting',startFailure);
          const ready=await waitStudioHostReady({id,profile,request:api,clock,
            allowed:()=>!closed&&audioWanted()&&isCaptureAuthorized()===true&&ctx.state==='running'&&
              pc.connectionState==='connected'&&clock()<authorizedDeadline});
          if(!ready)throw new Error('Native Studio channel not ready');
        }
        if(!isCaptureAuthorized()){startFailure='stop-unconfirmed';throw new Error('Old Studio session not retired');}
        if(clock()>=authorizedDeadline){startFailure='start-gesture-expired';throw new Error('Studio gesture expired');}
        if(closed||!audioWanted()||ctx.state!=='running'||pc.connectionState!=='connected'||
           adapter.channel.readyState!=='open')throw new Error('Studio start cancelled');
        startFailure='host-start-rejected'; transition('starting',startFailure);
        captureAttempted=true;
        lastPacket=clock();
        const result=await timeout(api(path(),'POST',{start:true}),3000);
        if(closed) {
          // A start request can finish after session retirement; try to stop
          // that exact old session, never the current viewer's capture.
          try { await api(path(),'POST',{start:false}); } catch {}
          return false;
        }
        if(result?.active!==true) throw new Error('Studio capture unavailable');
        if(!audioWanted()){await dispose(true,false,true,'stopped-by-viewer');return false;}
        if(pc.connectionState!=='connected'){await dispose(true,true,true,'connection-lost');return false;}
        hostStarted=true; progress.reset();congestion.reset();lastWatchdog=clock(); transition('awaiting-packets'); maybeActivate();
        watchdog=setInterval(()=>{
          if(closed)return;
          if(!audioWanted()){void dispose(true,false,true,'stopped-by-viewer');return;}
          if(ctx.state==='closed'){void dispose(true,true,true,'audio-context-closed');return;}
          const now=clock(),elapsed=Math.min(500,Math.max(0,now-lastWatchdog));lastWatchdog=now;
          if(ctx.state!=='running'){
            // No media progress is expected while browser output is paused.
            lastPacket=now;progress.reset();congestion.reset();return;
          }
          if(longPacket&&!active){
            primeRunningMs+=elapsed;
            if(primeRunningMs>6000){void dispose(true,true,true,'pcm-prime-timeout');return;}
          }
          requestStats();
          if(clock()-lastPacket>2000) void dispose(true,true,true,'packet-timeout');
        },250);
        return true;
      } catch (error) {
        const status=error?.status;
        if(startFailure==='host-start-rejected' && Number.isInteger(status) && status>=400 && status<=599)
          startFailure+='-'+status;
        await dispose(true,true,true,startFailure);
        return false;
      }

  }

  return {
    profile,
    get active(){return active;},
    diagnostics(){
      requestStats();
      return {...diagnostic,channelState:adapter.channel.readyState,contextState:ctx.state,
        pcmGain:gain?.gain.value>0.5?'on':'off'};
    },
    setConcealment(value){
      if(closed||!['strict','comfort'].includes(value))return false;
      try{node.port.postMessage({type:'concealment',mode:value});diagnostic.concealmentRequested=value;return true;}catch{return false;}
    },
    offer:{version:pcmWireVersion(profile),...pcmFormat(profile)},
    confirm(answer) {
      if(closed) return false;
      const selected=answer?.studioPCM;
      confirmed=!closed && selected?.version===pcmWireVersion(profile) && samePCMFormat(profile,selected);
      if(confirmed) {
        diagnostic.selected=pcmFormat(profile);
        transition(startPermit?'waiting-connection':'waiting-gesture',startPermit?'retry-connecting':permitReason);
      } else {
        const reason=selected?'offer-profile-mismatch':'offer-not-acknowledged';
        void dispose(false,false,false,reason);
        transition('fallback',reason);
      }
      return confirmed;
    },
    // Existing connected lane requires a real browser gesture. An automatic
    // attempt is permitted only with the one-use context reserved synchronously
    // by the same explicit retry action, never on a generic reconnect.
    start(id,event) {
      if(!gestureCheck(event))return Promise.resolve(false);
      return beginStart(id,false);
    },
    get hasPendingStart(){return Boolean(startPermit)&&!closed&&!starting;},
    get mayHaveCapture(){return captureAttempted;},
    whenStopped(){return cleanupPromise;},
    startAuthorized(id) {
      if(!startPermit||!canStart(id))return Promise.resolve(false);
      const deadline=startPermit.deadline,allowed=startPermit.consume();
      clearPermit();
      if(!allowed){transition('waiting-gesture','start-gesture-expired');return Promise.resolve(false);}
      return beginStart(id,true,deadline);
    },
    connectionLost() {
      if(closed)return Promise.resolve();
      if(starting||captureAttempted||hostStarted||active)return dispose(true,true,true,'connection-lost');
      expirePermit('connection-lost');
      return Promise.resolve();
    },
    stop(){return dispose(true,false,true,'stopped-by-viewer');},
    fallback(reason='host-capture-failed'){return dispose(true,true,true,reason==='host-opt-in-off'?reason:'host-capture-failed');},
    retire(){return dispose(true,false,false,'session-retired');},
  };
}
