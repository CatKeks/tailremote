// Reverse mic experiment only: separate explicit user gesture, no default
// capture/permission. Ordinary program audio remains Opus in this mode.
import {PCM_VERSION} from './pcm-audio-wire.js';
import {openStudioPCMChannel} from './studio-pcm-channel.js';
const profile=Object.freeze({rate:48000,bits:16});
export function chooseStudioMic({host,search,secureContext}){
  const query=new URLSearchParams(search??'');
  return secureContext===true&&host?.platform==='windows'&&host.studioMicVersion===PCM_VERSION&&
    query.get('studioMic')==='48000-16'&&!query.has('studioPCM') ? profile:null;
}
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
async function limit(p,ms){
  let t;try{return await Promise.race([p,new Promise((_,rej)=>{t=setTimeout(()=>rej(new Error('Studio mic timeout')),ms);})]);}
  finally{clearTimeout(t);}
}
export function prepareStudioMic({pc,api,onState,onFallback,mediaDevices=globalThis.navigator?.mediaDevices,
  AudioContextClass=globalThis.AudioContext,WorkletNodeClass=globalThis.AudioWorkletNode}={}){
  if(!mediaDevices?.getUserMedia||typeof AudioContextClass!=='function'||typeof WorkletNodeClass!=='function')return null;
  const caps={pcmVersion:PCM_VERSION,enabled:true,formats:[profile]};
  const adapter=openStudioPCMChannel(pc,{local:caps,remote:caps,preferred:profile,authorized:true});
  if(!adapter)return null;
  let confirmed=false,closed=false,starting=false,active=false,attempted=false,id=null,ctx=null,stream=null,node=null,source=null,gain=null;
  const path=()=>'/api/sessions/'+encodeURIComponent(id)+'/studio-mic';
  const tracksOff=()=>{for(const t of stream?.getTracks()??[])t.stop();};
  async function stop(notify=true,fallback=false){
    if(closed)return;
    closed=true;active=false;starting=false;
    try{node?.port.postMessage({type:'stop'});source?.disconnect();node?.disconnect();gain?.disconnect();}catch{}
    tracksOff();
    try{adapter.close();}catch{}
    if(ctx)ctx.close().catch(()=>{});
    onState?.('stopped');
    let stopFailed=false;
    if(notify&&attempted&&id){try{await limit(api(path(),'POST',{start:false}),2000);}catch{stopFailed=true;}}
    if(fallback||stopFailed)onFallback?.({stopFailed});
  }
  adapter.channel.addEventListener('close',()=>{if(!closed)void stop(true,true);});
  return {
    get active(){return active;},get starting(){return starting;},get closed(){return closed;},
    offer:{version:PCM_VERSION,...profile},
    confirm(answer){
      const p=answer?.studioMic;
      confirmed=!closed&&p?.version===PCM_VERSION&&p.rate===48000&&p.bits===16;
      if(!confirmed)void stop(false,false);
      return confirmed;
    },
    async devices(){
      try{return (await mediaDevices.enumerateDevices()).filter(d=>d.kind==='audioinput').map(d=>({id:d.deviceId,label:d.label}));}
      catch{return [];}
    },
    // Only invoked by the dedicated mic control's explicit click. Browser
    // permission and local audio Worklet are established BEFORE host start.
    async start(sessionId,deviceId=''){
      if(closed||starting||active||!confirmed||!sessionId||pc.connectionState!=='connected')return false;
      starting=true;id=sessionId;onState?.('requesting');
      try{
        ctx=new AudioContextClass({sampleRate:48000});
        if(ctx.sampleRate!==48000||!ctx.audioWorklet)throw new Error('Mic audio rate unavailable');
        const resumed=ctx.resume().then(()=>true,()=>false);
        stream=await mediaDevices.getUserMedia({audio:{
          ...(deviceId?{deviceId:{exact:deviceId}}:{}),channelCount:{ideal:2},sampleRate:{ideal:48000},
          autoGainControl:false,echoCancellation:false,noiseSuppression:false,
        },video:false});
        if(closed){tracksOff();return false;}
        if(!await limit(resumed,2000)||ctx.state!=='running')throw new Error('Mic context blocked');
        await ctx.audioWorklet.addModule('/studio-pcm-mic-worklet.js');
        if(closed){tracksOff();return false;}
        source=ctx.createMediaStreamSource(stream);
        node=new WorkletNodeClass(ctx,'studio-pcm-mic',{numberOfInputs:1,numberOfOutputs:1,outputChannelCount:[2]});
        gain=ctx.createGain();gain.gain.value=0;source.connect(node);node.connect(gain);gain.connect(ctx.destination);
        node.port.onmessage=({data})=>{
          if(data?.type==='packet'&&active&&!closed)adapter.send(data.packet);
          else if(data?.type==='error')void stop(true,true);
        };
        node.onprocessorerror=()=>void stop(true,true);
        for(const t of stream.getTracks())t.addEventListener('ended',()=>{if(!closed)void stop(true,true);});
        const deadline=performance.now()+1500;
        while(adapter.channel.readyState!=='open'&&performance.now()<deadline&&!closed)await sleep(20);
        if(closed||adapter.channel.readyState!=='open')throw new Error('Mic channel unavailable');
        attempted=true;
        const response=await limit(api(path(),'POST',{start:true}),3000);
        if(closed){try{await api(path(),'POST',{start:false});}catch{}return false;}
        if(response?.active!==true)throw new Error('Virtual endpoint unavailable');
        active=true;starting=false;node.port.postMessage({type:'start'});onState?.('active');return true;
      }catch{await stop(true,true);return false;}
    },
    stop(){return stop(true,false);},
    fallback(){return stop(true,true);},
    retire(){return stop(true,false);},
  };
}
