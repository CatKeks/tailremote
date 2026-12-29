import test from 'node:test';
import assert from 'node:assert/strict';
import {chooseStudioMic,prepareStudioMic} from '../web/studio-pcm-mic-session.js';
import {StudioMicPacketizer} from '../web/studio-pcm-mic-worklet.js';
import {decodePCM,PCM_SAMPLES} from '../web/pcm-audio-wire.js';
const profile={rate:48000,bits:16};
const choice={host:{platform:'windows',studioMicVersion:2},search:'?studioMic=48000-16',secureContext:true};
test('mic gate separate, secure, host selected, exact 48k16 only',()=>{
  assert.deepEqual(chooseStudioMic(choice),profile);
  for(const override of [{secureContext:false},{host:{platform:'macos',studioMicVersion:2}},
      {host:{platform:'windows'}},{search:''},{search:'?studioMic=48000-24'},
      {search:'?studioMic=48000-16&studioPCM=48000-16'}])
    assert.equal(chooseStudioMic({...choice,...override}),null);
});
test('mic packetizer inactive by default, stereo/explicit mono duplicate, irreversible stop',()=>{
  const packets=[],p=new StudioMicPacketizer(48000,x=>packets.push(x));
  let left=new Float32Array(120);left[0]=-1;left[1]=1;
  assert(p.push(left));assert.equal(packets.length,0);
  p.start();p.push(left.slice(0,60));p.push(left.slice(60));
  assert.equal(packets.length,1);assert.equal(packets[0].samples[0],-32768);assert.equal(packets[0].samples[1],-32768);
  assert.equal(packets[0].samples[2],32767);assert.equal(packets[0].samples[3],32767);
  const right=new Float32Array(120);right[0]=0.5;p.push(left,right);
  assert.equal(packets[1].sequence,1);assert.equal(packets[1].frameStart,120n);
  assert.equal(packets[1].samples[0],-32768);assert.equal(packets[1].samples[1],16384);
  p.stop();p.start();p.push(left);assert.equal(packets.length,2);
});
function fake({deny=false,hostFail=false}={}){
  let permissionResolve;
  const calls=[],gum=[],sent=[],states=[],stops=[],events=new Map();
  const track={stop(){stops.push(1);},addEventListener(){}};
  const stream={getTracks:()=>[track]};
  const channel={readyState:'open',bufferedAmount:0,
    addEventListener(n,fn){if(!events.has(n))events.set(n,new Set());events.get(n).add(fn);},
    removeEventListener(n,fn){events.get(n)?.delete(fn);},
    close(){this.readyState='closed';for(const fn of [...(events.get('close')??[])])fn({});},
    send(p){sent.push(p);}
  };
  const pc={connectionState:'connected',createDataChannel(label,opts){assert.equal(label,'studio-pcm-v2');assert.deepEqual(opts,{ordered:false,maxRetransmits:0});return channel;}};
  const mediaDevices={enumerateDevices:async()=>[{kind:'audioinput',deviceId:'chosen',label:'mic'}],
    getUserMedia:opts=>{gum.push(opts);if(deny)return Promise.reject(new Error('denied'));return new Promise(r=>{permissionResolve=()=>r(stream);});}};
  let node;
  class Context {
    constructor(o){this.sampleRate=o.sampleRate;this.state='suspended';this.audioWorklet={addModule:async()=>{}};}
    async resume(){this.state='running';}
    async close(){this.state='closed';}
    createMediaStreamSource(){return {connect(){},disconnect(){}};}
    createGain(){return {gain:{value:0},connect(){},disconnect(){}};}
  }
  class Node {
    constructor(){node=this;this.port={postMessage:()=>{}};}
    connect(){}disconnect(){}
  }
  const api=async(path,method,body)=>{calls.push({path,body});if(body.start&&hostFail)throw new Error('endpoint rejected');return {active:body.start};};
  const mic=prepareStudioMic({pc,api,mediaDevices,AudioContextClass:Context,WorkletNodeClass:Node,onState:x=>states.push(x)});
  return {mic,calls,gum,sent,states,stops,permit:()=>permissionResolve(),
    push:()=>node?.port?.onmessage?.({data:{type:'packet',packet:{format:profile,sequence:0,frameStart:0n,samples:new Int32Array(PCM_SAMPLES)}}})};
}
test('browser source permission and selected device first, then authenticated host start, then packets',async()=>{
  const f=fake();
  assert(f.mic);assert.equal(f.gum.length,0);
  assert.equal(await f.mic.start('id','chosen'),false);
  assert.equal(f.gum.length,0);
  assert(f.mic.confirm({studioMic:{version:2,...profile}}));
  const starting=f.mic.start('id','chosen');
  assert.equal(f.gum.length,1);
  assert.equal(f.gum[0].audio.deviceId.exact,'chosen');
  assert.equal(f.calls.length,0); // permission pending
  f.permit();
  assert.equal(await starting,true);
  assert.deepEqual(f.calls,[{path:'/api/sessions/id/studio-mic',body:{start:true}}]);
  f.push();assert.equal(f.sent.length,1);
  assert(decodePCM(f.sent[0],profile));
  await f.mic.stop();assert.equal(f.stops.length,1);assert.deepEqual(f.calls[1].body,{start:false});
  f.push();assert.equal(f.sent.length,1);
});
test('permission deny never asks host; endpoint failure stops tracks; cancel pending permission stops late tracks',async()=>{
  const d=fake({deny:true});d.mic.confirm({studioMic:{version:2,...profile}});
  assert.equal(await d.mic.start('id'),false);assert.equal(d.calls.length,0);assert.equal(d.sent.length,0);
  const f=fake({hostFail:true});f.mic.confirm({studioMic:{version:2,...profile}});
  const starting=f.mic.start('id');f.permit();assert.equal(await starting,false);
  assert.deepEqual(f.calls.map(x=>x.body),[{start:true},{start:false}]);assert.equal(f.stops.length,1);
  const late=fake();late.mic.confirm({studioMic:{version:2,...profile}});
  const pending=late.mic.start('id');await late.mic.stop();late.permit();
  assert.equal(await pending,false);assert.equal(late.stops.length,1);assert.equal(late.calls.length,0);
});
