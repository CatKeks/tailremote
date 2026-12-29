// Gated Windows/Mac output-only Studio PCM viewer path. Production default is
// existing Opus. No microphone/source selection or capture is done here.
import {PCM_VERSION, isPCMFormat, samePCMFormat, packetBytes} from './pcm-audio-wire.js';
import {openStudioPCMChannel} from './studio-pcm-channel.js';

// Only fixed reason codes and validated numeric profiles go to diagnostics.
// Never expose raw URL queries, SDP, tokens, endpoint identities or error text.
export const AUDIO_PROFILES=Object.freeze(['opus','44100-16','44100-24','48000-16','48000-24']);
// Fixed receive-window memory; the target may grow only during sustained
// underrun/rebuffering, never from RTT alone nor from arbitrary packet input.
// Packet duration is 120 / sampleRate, so figures differ by selected rate.
export const STUDIO_BUFFER_MODES=Object.freeze({
  low:Object.freeze({target:8,maxTarget:24,capacity:64,adaptiveStep:4}),
  balanced:Object.freeze({target:24,maxTarget:40,capacity:128,adaptiveStep:4}),
  robust:Object.freeze({target:40,maxTarget:56,capacity:128,adaptiveStep:4}),
});
export function normalizeStudioBufferMode(value) {
  return typeof value==='string' && Object.hasOwn(STUDIO_BUFFER_MODES,value)?value:'balanced';
}
export function studioBufferConfig(value) {
  return STUDIO_BUFFER_MODES[normalizeStudioBufferMode(value)];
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
export function inspectStudioPCM({host, audio, search, audioProfile, secureContext, suppressed=false}) {
  const saved=normalizeAudioProfile(audioProfile);
  const text = saved==='opus'?null:saved ?? new URLSearchParams(search ?? '').get('studioPCM');
  const match = /^(44100|48000)-(16|24)$/.exec(text ?? '');
  const requested = match ? {rate:Number(match[1]),bits:Number(match[2])} : null;
  let stage = 'blocked', reason = '';
  if (text === null) { stage = 'opus'; reason = 'not-requested'; }
  else if (!requested) reason = 'invalid-profile';
  else if (suppressed) { stage = 'fallback'; reason = 'stop-unconfirmed'; }
  else if (secureContext !== true) reason = 'insecure-origin';
  else if (audio !== true) reason = 'audio-disabled';
  else if (host?.platform !== 'windows' && host?.platform !== 'macos') reason = 'unsupported-host';
  else if (host.studioPCMVersion !== PCM_VERSION) reason = 'host-not-enabled';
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
const sleep = ms => new Promise(r=>setTimeout(r,ms));
async function timeout(promise, ms) {
  let timer;
  try {
    return await Promise.race([promise,new Promise((_,reject)=>{timer=setTimeout(()=>reject(new Error('Studio timeout')),ms);})]);
  } finally { clearTimeout(timer); }
}

export async function prepareStudioPCM({pc, profile, api, onActive, onFallback, onDiagnostic, isAudioWanted=()=>true,
                                         bufferMode='balanced', AudioContextClass=globalThis.AudioContext,
                                         WorkletNodeClass=globalThis.AudioWorkletNode} = {}) {
  const mode=normalizeStudioBufferMode(bufferMode), buffer=studioBufferConfig(mode);
  const diagnostic={requested:isPCMFormat(profile)?{rate:profile.rate,bits:profile.bits}:null,
    bufferMode:mode,
    selected:null,stage:'preparing',reason:'',receivedPackets:0,receivedBytes:0,receivedSignalPackets:0,rxPeakDbfs:null,playout:null};
  const transition=(stage,reason='')=>{
    diagnostic.stage=stage; diagnostic.reason=reason;
    onDiagnostic?.({...diagnostic});
  };
  if (!isPCMFormat(profile) || typeof AudioContextClass !== 'function' ||
      typeof WorkletNodeClass !== 'function' || typeof api !== 'function') {
    transition('fallback','browser-audio-unavailable');
    return null;
  }
  let ctx, node, gain, adapter;
  let confirmed=false, closed=false, starting=false, captureAttempted=false, hostStarted=false;
  let active=false, primed=false, sessionId=null, watchdog=null, lastPacket=0, lastStatsRequest=-Infinity;
  let rxPeak=0,rxMeterPackets=0;
  const progress=createPlayoutProgressGuard();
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
      active=true;onActive?.(true);
      if(!closed&&audioWanted()&&gain)gain.gain.value=1;
      else changeActive(false);
    }
  }
  function requestStats(now=performance.now()) {
    if(closed||!node||now-lastStatsRequest<1000)return;
    lastStatsRequest=now;
    diagnostic.rxPeakDbfs=rxMeterPackets?db(rxPeak/scale):null;
    rxPeak=rxMeterPackets=0;
    try{node.port.postMessage({type:'stats'});}catch{}
  }
  const path = () => '/api/sessions/'+encodeURIComponent(sessionId)+'/studio';
  async function dispose(notifyHost=true, fallback=false, reportStopFailure=true, reason='stopped') {
    if(closed) return;
    closed=true;
    transition(fallback?'fallback':'stopped',reason);
    clearInterval(watchdog);
    progress.reset();
    changeActive(false);
    try { node?.port.postMessage({type:'stop'}); node?.disconnect(); gain?.disconnect(); } catch {}
    try { adapter?.close(); } catch {}
    if(ctx) ctx.close().catch(()=>{});
    let stopFailed=false;
    if(notifyHost && sessionId && captureAttempted) {
      try { await timeout(api(path(),'POST',{start:false}),2000); }
      catch { stopFailed=true; }
    }
    if(stopFailed && reportStopFailure) transition('fallback','stop-unconfirmed');
    if(fallback || (stopFailed && reportStopFailure)) onFallback?.({stopFailed});
  }
  function maybeActivate() {
    if(!closed && hostStarted && primed && ctx.state === 'running' && audioWanted()) {
      changeActive(true); transition('active');
    }
  }
  let prepareFailure='audio-context-create';
  try {
    ctx=new AudioContextClass({sampleRate:profile.rate});
    prepareFailure='audio-rate-or-worklet-unsupported';
    if(ctx.sampleRate!==profile.rate || !ctx.audioWorklet) throw new Error('Studio rate unsupported');
    prepareFailure='worklet-load';
    await ctx.audioWorklet.addModule('/studio-pcm-playout-worklet.js');
    prepareFailure='worklet-setup';
    node=new WorkletNodeClass(ctx,'studio-pcm-playout',{
      numberOfInputs:0, numberOfOutputs:1,outputChannelCount:[2],
      processorOptions:{format:profile,authorized:true,...buffer},
    });
    node.port.onmessage = ({data}) => {
      if (closed) return;
      if (data?.type === 'primed') { primed=true; maybeActivate(); }
      else if(data?.type==='stats') {
        const stats={};
        for(const key of ['accepted','dropped','invalidDrops','lateDrops','duplicateDrops','farDrops','gaps',
          'mediaFrames','playedPacketFrames','bufferedSilenceFrames','nonzeroRenderedFrames','underruns',
          'reanchors','skippedPackets','discardedOnReanchor','recoveryCandidates','highWater','target','queued','recoveryPending',
          'capacity','targetFloor','maxTarget','targetIncreases','preStartSilenceFrames','postStartSilenceFrames',
          'renderClockFrames','maxArrivalGapFrames','maxArrivalBurstPackets']) {
          if(Number.isSafeInteger(data.stats?.[key])&&data.stats[key]>=0) stats[key]=data.stats[key];
        }
        for(const key of ['renderPeakDbfs','renderRmsDbfs']){
          if(Number.isInteger(data.stats?.[key])&&data.stats[key]>=-120&&data.stats[key]<=0)stats[key]=data.stats[key];
          else stats[key]=null;
        }
        diagnostic.playout=stats;
        if(progress.sample({now:performance.now(),running:ctx.state==='running',
          authorized:hostStarted&&audioWanted(),stats})) void dispose(true,true,true,'playout-stalled');
      }
    };
    gain=ctx.createGain(); gain.gain.value=0;
    node.connect(gain); gain.connect(ctx.destination);
    prepareFailure='channel-setup';
    const caps={pcmVersion:PCM_VERSION,enabled:true,formats:[profile]};
    adapter=openStudioPCMChannel(pc,{local:caps,remote:caps,preferred:profile,authorized:true,
      onPacket:p=>{
        if(closed || !confirmed || !captureAttempted || ctx.state!=='running' || !audioWanted()) return;
        let peak=0;
        for(const sample of p.samples) peak=Math.max(peak,Math.abs(sample));
        if(peak>0)diagnostic.receivedSignalPackets++;
        rxPeak=Math.max(rxPeak,peak);rxMeterPackets++;
        node.port.postMessage({type:'packet',packet:p},[p.samples.buffer]);
        diagnostic.receivedPackets++; diagnostic.receivedBytes+=packetBytes(profile);
        lastPacket=performance.now();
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

  return {
    profile,
    get active(){return active;},
    diagnostics(){
      requestStats();
      return {...diagnostic,channelState:adapter.channel.readyState,contextState:ctx.state,
        pcmGain:gain?.gain.value>0.5?'on':'off'};
    },
    offer:{version:PCM_VERSION,rate:profile.rate,bits:profile.bits},
    confirm(answer) {
      if(closed) return false;
      const selected=answer?.studioPCM;
      confirmed=!closed && selected?.version===PCM_VERSION && samePCMFormat(profile,selected);
      if(confirmed) {
        diagnostic.selected={rate:profile.rate,bits:profile.bits};
        transition('waiting-gesture');
      } else {
        const reason=selected?'offer-profile-mismatch':'offer-not-acknowledged';
        void dispose(false,false,false,reason);
        transition('fallback',reason);
      }
      return confirmed;
    },
    // Called only from a user gesture after confirmed offer/connected peer.
    // Resume the audio context before asking the authorized host to capture.
    async start(id) {
      if(closed || !confirmed || starting || !id || pc.connectionState!=='connected' || !audioWanted()) return false;
      starting=true; sessionId=id;
      let startFailure='audio-context-resume';
      transition('starting',startFailure);
      try {
        await timeout(ctx.resume(),1500);
        if(closed || !audioWanted() || ctx.state!=='running') throw new Error('Studio audio unavailable');
        startFailure='channel-open-timeout'; transition('starting',startFailure);
        const deadline=performance.now()+1500;
        while(adapter.channel.readyState!=='open' && performance.now()<deadline && !closed) await sleep(20);
        if(closed || !audioWanted() || adapter.channel.readyState!=='open') throw new Error('Studio channel unavailable');
        startFailure='host-start-rejected'; transition('starting',startFailure);
        captureAttempted=true;
        lastPacket=performance.now();
        const result=await timeout(api(path(),'POST',{start:true}),3000);
        if(closed) {
          // A start request can finish after session retirement; try to stop
          // that exact old session, never the current viewer's capture.
          try { await api(path(),'POST',{start:false}); } catch {}
          return false;
        }
        if(result?.active!==true) throw new Error('Studio capture unavailable');
        if(!audioWanted()){await dispose(true,false,true,'stopped-by-viewer');return false;}
        hostStarted=true; progress.reset(); transition('awaiting-packets'); maybeActivate();
        watchdog=setInterval(()=>{
          if(closed)return;
          if(!audioWanted()){void dispose(true,false,true,'stopped-by-viewer');return;}
          if(ctx.state==='closed'){void dispose(true,true,true,'audio-context-closed');return;}
          if(ctx.state!=='running'){
            // No media progress is expected while browser output is paused.
            lastPacket=performance.now();progress.reset();return;
          }
          requestStats();
          if(performance.now()-lastPacket>2000) void dispose(true,true,true,'packet-timeout');
        },250);
        return true;
      } catch (error) {
        const status=error?.status;
        if(startFailure==='host-start-rejected' && Number.isInteger(status) && status>=400 && status<=599)
          startFailure+='-'+status;
        await dispose(true,true,true,startFailure);
        return false;
      }
    },
    stop(){return dispose(true,false,true,'stopped-by-viewer');},
    fallback(reason='host-capture-failed'){return dispose(true,true,true,reason==='host-opt-in-off'?reason:'host-capture-failed');},
    retire(){return dispose(true,false,false,'session-retired');},
  };
}
