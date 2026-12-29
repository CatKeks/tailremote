// Gated Windows/Mac output-only Studio PCM viewer path. Production default is
// existing Opus. No microphone/source selection or capture is done here.
import {PCM_VERSION, isPCMFormat, samePCMFormat} from './pcm-audio-wire.js';
import {openStudioPCMChannel} from './studio-pcm-channel.js';

export function chooseStudioPCM({host, audio, search, secureContext}) {
  if (secureContext !== true || audio !== true ||
      (host?.platform !== 'windows' && host?.platform !== 'macos') ||
      host.studioPCMVersion !== PCM_VERSION) return null;
  const text = new URLSearchParams(search ?? '').get('studioPCM');
  const match = /^(44100|48000)-(16|24)$/.exec(text ?? '');
  if (!match) return null;
  const rate = Number(match[1]);
  if (host.platform === 'macos' &&
      (!Array.isArray(host.studioPCMRates) || !host.studioPCMRates.includes(rate))) return null;
  return {rate,bits:Number(match[2])};
}
const sleep = ms => new Promise(r=>setTimeout(r,ms));
async function timeout(promise, ms) {
  let timer;
  try {
    return await Promise.race([promise,new Promise((_,reject)=>{timer=setTimeout(()=>reject(new Error('Studio timeout')),ms);})]);
  } finally { clearTimeout(timer); }
}

export async function prepareStudioPCM({pc, profile, api, onActive, onFallback,
                                         AudioContextClass=globalThis.AudioContext,
                                         WorkletNodeClass=globalThis.AudioWorkletNode} = {}) {
  if (!isPCMFormat(profile) || typeof AudioContextClass !== 'function' ||
      typeof WorkletNodeClass !== 'function' || typeof api !== 'function') return null;
  let ctx, node, gain, adapter;
  let confirmed=false, closed=false, starting=false, captureAttempted=false, hostStarted=false;
  let active=false, primed=false, sessionId=null, watchdog=null, lastPacket=0;
  const target=8;
  function changeActive(next) {
    if (active === next) return;
    active=next;
    if(gain) gain.gain.value=next?1:0;
    onActive?.(next);
  }
  const path = () => '/api/sessions/'+encodeURIComponent(sessionId)+'/studio';
  async function dispose(notifyHost=true, fallback=false, reportStopFailure=true) {
    if(closed) return;
    closed=true;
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
    if(fallback || (stopFailed && reportStopFailure)) onFallback?.({stopFailed});
  }
  function maybeActivate() {
    if(!closed && hostStarted && primed && ctx.state === 'running') changeActive(true);
  }
  try {
    ctx=new AudioContextClass({sampleRate:profile.rate});
    if(ctx.sampleRate!==profile.rate || !ctx.audioWorklet) throw new Error('Studio rate unsupported');
    await ctx.audioWorklet.addModule('/studio-pcm-playout-worklet.js');
    node=new WorkletNodeClass(ctx,'studio-pcm-playout',{
      numberOfInputs:0, numberOfOutputs:1,outputChannelCount:[2],
      processorOptions:{format:profile,authorized:true,target,capacity:32},
    });
    node.port.onmessage = ({data}) => {
      if (data?.type === 'primed') { primed=true; maybeActivate(); }
    };
    gain=ctx.createGain(); gain.gain.value=0;
    node.connect(gain); gain.connect(ctx.destination);
    const caps={pcmVersion:PCM_VERSION,enabled:true,formats:[profile]};
    adapter=openStudioPCMChannel(pc,{local:caps,remote:caps,preferred:profile,authorized:true,
      onPacket:p=>{
        if(closed || !confirmed || !captureAttempted || ctx.state!=='running') return;
        node.port.postMessage({type:'packet',packet:p},[p.samples.buffer]);
        lastPacket=performance.now();
        // The worklet, not an untrusted packet count, acknowledges prebuffer.
      },
    });
    if(!adapter) throw new Error('Studio profile negotiation failed');
    adapter.channel.addEventListener('close',()=>{if(!closed) void dispose(true,true);});
    node.onprocessorerror=()=>{if(!closed) void dispose(true,true);};
  } catch {
    await dispose(false,false);
    return null;
  }

  return {
    profile,
    get active(){return active;},
    offer:{version:PCM_VERSION,rate:profile.rate,bits:profile.bits},
    confirm(answer) {
      const selected=answer?.studioPCM;
      confirmed=!closed && selected?.version===PCM_VERSION && samePCMFormat(profile,selected);
      if(!confirmed) void dispose(false,false);
      return confirmed;
    },
    // Called only from a user gesture after confirmed offer/connected peer.
    // Resume the audio context before asking the authorized host to capture.
    async start(id) {
      if(closed || !confirmed || starting || !id || pc.connectionState!=='connected') return false;
      starting=true; sessionId=id;
      try {
        await timeout(ctx.resume(),1500);
        if(closed || ctx.state!=='running') throw new Error('Studio audio unavailable');
        const deadline=performance.now()+1500;
        while(adapter.channel.readyState!=='open' && performance.now()<deadline && !closed) await sleep(20);
        if(closed || adapter.channel.readyState!=='open') throw new Error('Studio channel unavailable');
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
        hostStarted=true; maybeActivate();
        watchdog=setInterval(()=>{
          if(!closed && performance.now()-lastPacket>2000) void dispose(true,true);
        },250);
        return true;
      } catch {
        await dispose(true,true);
        return false;
      }
    },
    stop(){return dispose(true,false);},
    fallback(){return dispose(true,true);},
    retire(){return dispose(true,false,false);},
  };
}
