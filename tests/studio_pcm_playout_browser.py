#!/usr/bin/env python3
"""Actual Chromium OfflineAudioContext/AudioWorklet PCM stereo regression.

Pure synthetic integer packets, no microphone/speaker, no production app.
Only loopback HTTP and isolated headless Chrome.
"""
from __future__ import annotations
import argparse
import http.server
import json
import subprocess
import tempfile
import threading
import time
from pathlib import Path

from e2e.smoke.cdp import CDPClient
from e2e.smoke.web_harness import find_chrome, launch_chrome

ROOT = Path(__file__).resolve().parent.parent
MODULES = {"/pcm-audio-wire.js", "/studio-pcm-playout-worklet.js", "/studio-pcm-mic-worklet.js"}
WEB_DIR = ROOT / "web"


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path == "/":
            data, kind = b"<!doctype html><title>Studio PCM offline playout</title>", "text/html"
        elif self.path in MODULES:
            data, kind = (WEB_DIR / self.path.lstrip("/")).read_bytes(), "text/javascript"
        elif self.path == "/favicon.ico":
            data, kind = b"", "image/x-icon"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)


JS = r"""
(async ({rate,bits,enabled,version=2}) => {
  const frames=version===3?(bits===16?240:160):120, length=3*frames+64;
  const format=version===3?{version,rate,bits,frames}:{rate,bits}, scale=bits === 16 ? 32768 : 8388608;
  const packet=i=>({
    format, sequence:(0xffffffff+i)>>>0,
    frameStart:BigInt.asUintN(64,0xffffffffffffff88n + BigInt(i*frames)),
    samples:Int32Array.from({length:2*frames},(_,j)=>j===0?-scale:j===1?scale-1:
      (i*43+j*7)%1000-500),
  });
  const p0=packet(0), p2=packet(2);
  const ctx=new OfflineAudioContext(2,length,rate);
  if (!ctx.audioWorklet) throw new Error('Offline AudioWorklet unsupported');
  await ctx.audioWorklet.addModule('/studio-pcm-playout-worklet.js');
  const node=new AudioWorkletNode(ctx,'studio-pcm-playout',{
    numberOfInputs:0,numberOfOutputs:1,outputChannelCount:[2],
    processorOptions:{format,authorized:enabled,target:2,capacity:8,initialPackets:[p2,p0]},
  });
  node.connect(ctx.destination);
  const actual=await ctx.startRendering();
  if (actual.numberOfChannels!==2 || actual.sampleRate!==rate || actual.length!==length)
    throw new Error('Unexpected rendered buffer format');
  let nonzero=0;
  for(let ch=0;ch<2;ch++){
    const data=actual.getChannelData(ch);
    for(let i=0;i<length;i++){
      let expected=0;
      if(enabled){
        if(i<frames) expected=p0.samples[i*2+ch]/scale;
        else if(i>=2*frames&&i<3*frames) expected=p2.samples[(i-2*frames)*2+ch]/scale;
      }
      if(data[i]!==expected) throw new Error('PCM render mismatch at '+i+'/'+ch+': '+data[i]+' expected '+expected);
      if(data[i]!==0) nonzero++;
    }
  }
  return {rate,bits,version,enabled,channels:actual.numberOfChannels,frames:actual.length,nonzero};
})
"""


RECOVERY_JS = r"""
(async ({rate,bits,version=2}) => {
  const frames=version===3?(bits===16?240:160):120, format=version===3?{version,rate,bits,frames}:{rate,bits}, scale=bits===16?32768:8388608;
  const packet=i=>({format,sequence:i,frameStart:BigInt(i*frames),
    samples:Int32Array.from({length:2*frames},(_,j)=>(j%2? -1:1)*scale*(i<4?0.125:((i-39)/8)))});
  const pauseFrame=version===3?2560:1024, length=8192, runFrames=4*frames;
  const ctx=new OfflineAudioContext(2,length,format.rate);
  await ctx.audioWorklet.addModule('/studio-pcm-playout-worklet.js');
  const node=new AudioWorkletNode(ctx,'studio-pcm-playout',{
    numberOfInputs:0,numberOfOutputs:1,outputChannelCount:[2],
    processorOptions:{format,authorized:true,target:4,capacity:32,
      initialPackets:[packet(0),packet(1),packet(2),packet(3)]}
  });
  node.connect(ctx.destination);
  const pause=ctx.suspend(pauseFrame/format.rate);
  const suspendedAgain=ctx.suspend(4096/format.rate);
  const rendering=ctx.startRendering();
  await pause;
  // >32 packet discontinuity, with candidate reorder and duplicate. No
  // explicit reset, no new authorization, no stale or malformed replay.
  const incoming=[packet(2),{...packet(40),frameStart:1n},packet(41),packet(41),packet(40),packet(42),packet(43)];
  for(const p of incoming)node.port.postMessage({type:'packet',packet:p});
  await new Promise(r=>setTimeout(r,40));
  await ctx.resume();
  await suspendedAgain;
  // Give the worker event loop another opportunity to pick up pending port
  // messages in OfflineAudioContext without modifying production behavior.
  await new Promise(r=>setTimeout(r,40));
  await ctx.resume();
  const actual=await rendering, l=actual.getChannelData(0),r=actual.getChannelData(1);
  for(let i=0;i<runFrames;i++)if(l[i]!==0.125||r[i]!==-0.125)throw new Error('initial run mismatch');
  for(let i=runFrames;i<pauseFrame;i++)if(l[i]!==0||r[i]!==0)throw new Error('stale audio replayed before recovery');
  // Locate the new run after a real rendered underrun. Its exact start may
  // vary by browser's worklet message scheduling, but its content/order cannot.
  let start=-1;
  for(let i=pauseFrame;i<length;i++)if(l[i]!==0||r[i]!==0){start=i;break;}
  if(start<0||start+runFrames>length)throw new Error('no resumed nonzero PCM run');
  for(let i=0;i<480;i++){
    const expected=(Math.floor(i/frames)+1)/8;
    if(l[start+i]!==expected||r[start+i]!==-expected)throw new Error('recovered PCM order/content mismatch '+i);
  }
  for(let i=start+runFrames;i<length;i++)if(l[i]!==0||r[i]!==0)throw new Error('unexpected replay after recovery');
  return {rate:format.rate,bits:format.bits,version,skippedPackets:36,recoveredFrames:runFrames,initialFrames:runFrames,renderedNonzero:2*runFrames};
})()
"""

ADAPTIVE_JS = r"""
(async ({rate,bits,version=2}) => {
  const frames=version===3?(bits===16?240:160):120,format=version===3?{version,rate,bits,frames}:{rate,bits}, scale=bits===16?32768:8388608;
  const packet=i=>({format,sequence:i,frameStart:BigInt(i*frames),
    samples:Int32Array.from({length:2*frames},(_,j)=>(j%2?-1:1)*scale*(i<8?0.125:0.25))});
  const interval=version===3?4096:2048;
  const ctx=new OfflineAudioContext(2,4*interval,rate);
  await ctx.audioWorklet.addModule('/studio-pcm-playout-worklet.js');
  const node=new AudioWorkletNode(ctx,'studio-pcm-playout',{
    numberOfInputs:0,numberOfOutputs:1,outputChannelCount:[2],
    processorOptions:{format,authorized:true,target:8,maxTarget:12,capacity:64,adaptiveStep:4,
      initialPackets:Array.from({length:8},(_,i)=>packet(i))}
  });
  node.connect(ctx.destination);
  const first=ctx.suspend(interval/rate), second=ctx.suspend(2*interval/rate), third=ctx.suspend(3*interval/rate);
  const rendering=ctx.startRendering();
  await first;
  // After rendered underrun new target is 12. Eleven packets must not
  // start it; ordinary old fixed target 8 would render them immediately.
  for(let i=8;i<19;i++)node.port.postMessage({type:'packet',packet:packet(i)});
  await new Promise(r=>setTimeout(r,40));await ctx.resume();
  await second;
  node.port.postMessage({type:'packet',packet:packet(19)});
  await new Promise(r=>setTimeout(r,40));await ctx.resume();
  await third;await new Promise(r=>setTimeout(r,40));await ctx.resume();
  const actual=await rendering, l=actual.getChannelData(0),r=actual.getChannelData(1);
  for(let i=0;i<8*frames;i++)if(l[i]!==0.125||r[i]!==-0.125)throw new Error('initial target run mismatch');
  for(let i=8*frames;i<2*interval;i++)if(l[i]!==0||r[i]!==0)throw new Error('stale or premature playout below adaptive target');
  let start=-1;
  for(let i=2*interval;i<l.length;i++)if(l[i]!==0||r[i]!==0){start=i;break;}
  if(start<0||start+12*frames>l.length)throw new Error('adaptive refill not rendered');
  for(let i=0;i<12*frames;i++)if(l[start+i]!==0.25||r[start+i]!==-0.25)throw new Error('resumed audio was altered');
  for(let i=start+12*frames;i<l.length;i++)if(l[i]!==0||r[i]!==0)throw new Error('stale replay');
  return {rate,bits,version,firstFrames:8*frames,refillFrames:12*frames,initialTarget:8,refillTarget:12};
})()
"""

COMFORT_JS = r"""
(async ({rate,bits,silent=false,enabled=true})=>{
  const frames=bits===16?240:160,format={version:3,rate,bits,frames},scale=2**(bits-1),length=5*frames+128;
  const packet=i=>({format,sequence:i,frameStart:BigInt(i*frames),
    samples:Int32Array.from({length:2*frames},(_,j)=>silent?0:Math.round(scale*(j%2?-1:1)*(.25+.125*Math.sin((i*frames+j/2)*.07))))});
  const real=[packet(0),packet(2),packet(4)];
  const ctx=new OfflineAudioContext(2,length,rate);
  await ctx.audioWorklet.addModule('/studio-pcm-playout-worklet.js');
  const node=new AudioWorkletNode(ctx,'studio-pcm-playout',{numberOfInputs:0,numberOfOutputs:1,outputChannelCount:[2],
    processorOptions:{format,authorized:enabled,target:2,capacity:8,initialPackets:real,concealment:'strict'}});
  node.connect(ctx.destination);
  let acknowledged=false;
  node.port.onmessage=({data})=>{if(data?.type==='concealment'&&data.mode==='comfort')acknowledged=true;};
  const pause=ctx.suspend(Math.ceil(2*frames/128)*128/rate),rendering=ctx.startRendering();
  await pause;
  node.port.postMessage({type:'concealment',mode:'comfort'});
  await new Promise(r=>setTimeout(r,40));await ctx.resume();
  const actual=await rendering;
  await new Promise(r=>setTimeout(r,30));
  if(enabled&&!acknowledged)throw Error('Live concealment mode not acknowledged');
  if(!enabled&&acknowledged)throw Error('Unauthorized worklet accepted concealment change');
  const ramp=Math.round(rate*.0007);
  let strictPeak=0,comfortPeak=0;
  for(let ch=0;ch<2;ch++){
    const data=actual.getChannelData(ch);
    if(!enabled||silent){if(data.some(v=>v!==0))throw Error('Generated sound in disabled or digital silence');continue;}
    for(let i=0;i<length;i++){
      const n=Math.floor(i/frames),offset=i%frames;
      if(n<5&&n%2===0&&data[i]!==real[n/2].samples[offset*2+ch]/scale)throw Error('Received PCM altered '+i);
      if(n===1&&data[i]!==0)throw Error('Strict gap not zero');
      if(n===3&&offset>=ramp&&offset<frames-ramp&&data[i]!==0)throw Error('Comfort generated audio outside bounded edges');
      if(i>=5*frames+ramp&&data[i]!==0)throw Error('Comfort underrun synthetic tail outside bound');
    }
    for(const n of [1,2])strictPeak=Math.max(strictPeak,Math.abs(data[n*frames]-data[n*frames-1]));
    for(const n of [3,4])comfortPeak=Math.max(comfortPeak,Math.abs(data[n*frames]-data[n*frames-1]));
  }
  if(enabled&&!silent&&!(comfortPeak<strictPeak*.15))throw Error('No observed boundary improvement '+strictPeak+' -> '+comfortPeak);
  return {rate,bits,frames,enabled,silent,acknowledged,strictPeak,comfortPeak,receivedFrames:enabled?3*frames:0,missingFrames:enabled?2*frames:0,rampFrames:ramp};
})
"""

MIC_JS = r"""
(async () => {
  const ctx=new OfflineAudioContext(2,480,48000);
  await ctx.audioWorklet.addModule('/studio-pcm-mic-worklet.js');
  const node=new AudioWorkletNode(ctx,'studio-pcm-mic',{numberOfInputs:1,numberOfOutputs:1,outputChannelCount:[2]});
  const src=ctx.createBufferSource(), buffer=ctx.createBuffer(1,480,48000);
  buffer.getChannelData(0).fill(0.25);
  src.buffer=buffer;src.connect(node);node.connect(ctx.destination);
  const packets=[];
  node.port.onmessage=({data})=>{if(data?.type==='packet')packets.push(data.packet);};
  src.start();
  const output=await ctx.startRendering();
  await new Promise(r=>setTimeout(r,50));
  for(let ch=0;ch<2;ch++)if(output.getChannelData(ch).some(x=>x!==0))throw new Error('Mic monitoring leaked');
  if(packets.length)throw new Error('Mic emitted without explicit start');
  return {frames:output.length,unauthorizedPackets:packets.length,monitoring:'silent'};
})()
"""


def main() -> int:
    parser=argparse.ArgumentParser()
    parser.add_argument("--chrome")
    parser.add_argument("--web-dir", type=Path, default=ROOT/"web")
    args=parser.parse_args()
    global WEB_DIR
    WEB_DIR=args.web_dir.resolve(strict=True)
    chrome=find_chrome(args.chrome)
    server=http.server.ThreadingHTTPServer(("127.0.0.1",0),Handler)
    server_thread=threading.Thread(target=server.serve_forever,daemon=True)
    server_thread.start()
    try:
        with tempfile.TemporaryDirectory(prefix="studio-pcm-offline-",ignore_cleanup_errors=True) as td:
            proc,ws_url=launch_chrome(chrome,Path(td))
            cdp=None
            try:
                cdp=CDPClient(ws_url, timeout=30.0, handshake_timeout=15.0)
                target_id=cdp.call("Target.createTarget",{"url":"about:blank"})["targetId"]
                sid=cdp.call("Target.attachToTarget",{"targetId":target_id,"flatten":True})["sessionId"]
                cdp.call("Page.enable",session_id=sid)
                cdp.call("Runtime.enable",session_id=sid)
                cdp.call("Page.navigate",{"url":f"http://127.0.0.1:{server.server_port}/"},session_id=sid)
                deadline=time.monotonic()+10
                while time.monotonic()<deadline:
                    try:
                        if cdp.evaluate("document.title==='Studio PCM offline playout'",sid):
                            break
                    except RuntimeError:
                        pass
                    time.sleep(0.05)
                else:
                    raise RuntimeError("Offline fixture page failed to load")
                scenarios=[(r,b,True,v) for v in (2,3) for r in (44100,48000) for b in (16,24)] + [(48000,24,False,2),(44100,16,False,3)]
                for rate,bits,enabled,version in scenarios:
                    cfg=json.dumps({"rate":rate,"bits":bits,"enabled":enabled,"version":version})
                    result=cdp.evaluate(f"({JS})({cfg})",sid,timeout=30.0)
                    print("Offline AudioWorklet:",result)
                for version,rate,bits in [(v,r,b) for v in (2,3) for r in (44100,48000) for b in (16,24)]:
                    cfg=json.dumps({"rate":rate,"bits":bits,"version":version})
                    recovery=cdp.evaluate(RECOVERY_JS.replace("})()", "})("+cfg+")"),sid,timeout=30.0)
                    print("Offline AudioWorklet bounded underrun/discontinuity recovery:",recovery)
                for version,rate,bits in [(v,r,b) for v in (2,3) for r in (44100,48000) for b in (16,24)]:
                    cfg=json.dumps({"rate":rate,"bits":bits,"version":version})
                    adaptive=cdp.evaluate(ADAPTIVE_JS.replace("})()", "})("+cfg+")"),sid,timeout=30.0)
                    print("Offline AudioWorklet adaptive target with exact refill:",adaptive)
                for rate,bits in [(44100,16),(48000,24)]:
                    for silent,enabled in [(False,True),(True,True),(False,False)]:
                        cfg=json.dumps({"rate":rate,"bits":bits,"silent":silent,"enabled":enabled})
                        comfort=cdp.evaluate(f"({COMFORT_JS})({cfg})",sid,timeout=30.0)
                        print("Offline AudioWorklet optional comfort mode:",comfort)
                if (WEB_DIR / "studio-pcm-mic-worklet.js").is_file():
                    mic = cdp.evaluate(MIC_JS,sid,timeout=30.0)
                    print("Offline Mic Worklet default-deny/silent monitor:",mic)
            finally:
                if cdp:
                    try:
                        cdp.call("Browser.close",timeout=3.0)
                    except (RuntimeError,TimeoutError):
                        pass
                    cdp.close()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.terminate()
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait(timeout=5)
    finally:
        server.shutdown()
        server.server_close()
        server_thread.join(timeout=5)
    print("Studio synthetic OfflineAudioContext/AudioWorklet playout: PASS (10 profiles/states + 8 underrun recovery + 8 adaptive target profiles + 6 comfort mode cases)")
    return 0


if __name__=="__main__":
    raise SystemExit(main())
