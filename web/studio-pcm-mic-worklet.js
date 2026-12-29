// Experimental explicit reverse mic source: local float -> signed PCM16 at
// exact 48 kHz, 120 stereo frames. No monitoring output. Device selection,
// permission and authenticated host destination start are owned by the viewer.
const FRAMES=120,SAMPLES=240;
const profile=Object.freeze({rate:48000,bits:16});
function q(v) {
  if(!Number.isFinite(v))return 0;
  if(v<=-1)return -32768;
  if(v>=1)return 32767;
  const n=v*32768;
  return Math.max(-32768,Math.min(32767,Math.trunc(n+(n<0?-0.5:0.5))));
}
export class StudioMicPacketizer {
  constructor(rate,emit){
    if(rate!==48000||typeof emit!=='function')throw new RangeError('Studio mic requires 48 kHz');
    this.emit=emit;this.samples=new Int32Array(SAMPLES);this.offset=0;
    this.seq=0;this.frame=0n;this.active=false;this.stopped=false;
  }
  start(){if(!this.stopped)this.active=true;}
  stop(){this.active=false;this.stopped=true;this.offset=0;this.samples.fill(0);}
  push(left,right=null){
    if(!this.active)return true;
    if(!(left instanceof Float32Array)|| (right!==null&&(!(right instanceof Float32Array)||right.length!==left.length)))return false;
    for(let i=0;i<left.length;i++){
      this.samples[this.offset*2]=q(left[i]);
      this.samples[this.offset*2+1]=q(right?right[i]:left[i]); // explicit mono duplication
      if(++this.offset===FRAMES){
        const samples=this.samples.slice();
        this.emit({format:profile,sequence:this.seq,frameStart:this.frame,samples});
        this.seq=(this.seq+1)>>>0;this.frame=BigInt.asUintN(64,this.frame+120n);this.offset=0;
      }
    }
    return true;
  }
}
if(typeof registerProcessor==='function'&&typeof AudioWorkletProcessor==='function'){
  class StudioMicWorklet extends AudioWorkletProcessor{
    constructor(){
      super();
      this.src=new StudioMicPacketizer(sampleRate,p=>this.port.postMessage({type:'packet',packet:p},[p.samples.buffer]));
      this.port.onmessage=({data})=>{
        if(data?.type==='start')this.src.start();
        else if(data?.type==='stop')this.src.stop();
      };
    }
    process(inputs,outputs){
      for(const ch of outputs[0]??[])ch.fill(0);
      const bus=inputs[0];
      if(bus?.length>2|| (bus?.length && !this.src.push(bus[0],bus[1]??null))){
        this.src.stop();this.port.postMessage({type:'error'});
      }
      return true;
    }
  }
  registerProcessor('studio-pcm-mic',StudioMicWorklet);
}
