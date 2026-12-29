// Gated Windows/Mac output-only Studio PCM viewer path. Production default is
// existing Opus. No microphone/source selection or capture is done here.
import {PCM_VERSION, isPCMFormat, samePCMFormat, packetBytes} from './pcm-audio-wire.js';
import {openStudioPCMChannel} from './studio-pcm-channel.js';

// Only fixed reason codes and validated numeric profiles go to diagnostics.
// Never expose raw URL queries, SDP, tokens, endpoint identities or error text.
export function inspectStudioPCM({host, audio, search, secureContext, suppressed=false}) {
  const text = new URLSearchParams(search ?? '').get('studioPCM');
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
const sleep = ms => new Promise(r=>setTimeout(r,ms));
async function timeout(promise, ms) {
  let timer;
  try {
    return await Promise.race([promise,new Promise((_,reject)=>{timer=setTimeout(()=>reject(new Error('Studio timeout')),ms);})]);
  } finally { clearTimeout(timer); }
}

export async function prepareStudioPCM({pc, profile, api, onActive, onFallback, onDiagnostic,
                                         AudioContextClass=globalThis.AudioContext,
                                         WorkletNodeClass=globalThis.AudioWorkletNode} = {}) {
  const diagnostic={requested:isPCMFormat(profile)?{rate:profile.rate,bits:profile.bits}:null,
    selected:null,stage:'preparing',reason:'',receivedPackets:0,receivedBytes:0,playout:null};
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
  const target=8;
  function changeActive(next) {
    if (active === next) return;
    active=next;
    if(gain) gain.gain.value=next?1:0;
    onActive?.(next);
  }
  const path = () => '/api/sessions/'+encodeURIComponent(sessionId)+'/studio';
  async function dispose(notifyHost=true, fallback=false, reportStopFailure=true, reason='stopped') {
    if(closed) return;
    closed=true;
    transition(fallback?'fallback':'stopped',reason);
    clearInterval(watchdog);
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
    if(!closed && hostStarted && primed && ctx.state === 'running') {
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
      processorOptions:{format:profile,authorized:true,target,capacity:32},
    });
    node.port.onmessage = ({data}) => {
      if (closed) return;
      if (data?.type === 'primed') { primed=true; maybeActivate(); }
      else if(data?.type==='stats') {
        const stats={};
        for(const key of ['accepted','dropped','gaps','mediaFrames','bufferedSilenceFrames']) {
          if(Number.isSafeInteger(data.stats?.[key])&&data.stats[key]>=0) stats[key]=data.stats[key];
        }
        diagnostic.playout=stats;
      }
    };
    gain=ctx.createGain(); gain.gain.value=0;
    node.connect(gain); gain.connect(ctx.destination);
    prepareFailure='channel-setup';
    const caps={pcmVersion:PCM_VERSION,enabled:true,formats:[profile]};
    adapter=openStudioPCMChannel(pc,{local:caps,remote:caps,preferred:profile,authorized:true,
      onPacket:p=>{
        if(closed || !confirmed || !captureAttempted || ctx.state!=='running') return;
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
      const now=performance.now();
      if(!closed && now-lastStatsRequest>=1000){
        lastStatsRequest=now;
        try { node.port.postMessage({type:'stats'}); } catch {}
      }
      return {...diagnostic,channelState:adapter.channel.readyState};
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
      if(closed || !confirmed || starting || !id || pc.connectionState!=='connected') return false;
      starting=true; sessionId=id;
      let startFailure='audio-context-resume';
      transition('starting',startFailure);
      try {
        await timeout(ctx.resume(),1500);
        if(closed || ctx.state!=='running') throw new Error('Studio audio unavailable');
        startFailure='channel-open-timeout'; transition('starting',startFailure);
        const deadline=performance.now()+1500;
        while(adapter.channel.readyState!=='open' && performance.now()<deadline && !closed) await sleep(20);
        if(closed || adapter.channel.readyState!=='open') throw new Error('Studio channel unavailable');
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
        hostStarted=true; transition('awaiting-packets'); maybeActivate();
        watchdog=setInterval(()=>{
          if(!closed && performance.now()-lastPacket>2000) void dispose(true,true,true,'packet-timeout');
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
    fallback(){return dispose(true,true,true,'host-capture-failed');},
    retire(){return dispose(true,false,false,'session-retired');},
  };
}
