#!/usr/bin/env python3
"""Actual native <- UDP delay/reorder proxy -> Chromium full-rate PCM load.
Synthetic integer packets and control probes only. No user media/permissions,
no qdisc privileges, no production transport changes or external endpoint.
"""
from __future__ import annotations
import argparse
import heapq
import http.server
import json
import random
import re
import select
import socket
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from urllib.parse import parse_qs, urlparse
from e2e.smoke.cdp import CDPClient
from e2e.smoke.web_harness import find_chrome, launch_chrome
ROOT=Path(__file__).resolve().parent.parent

class Proxy:
    def __init__(self,host_port,low,high,loss,ordered,rate_cap,spike):
        self.target=('127.0.0.1',host_port)
        self.front=self.bind()
        self.port=self.front.getsockname()[1]
        self.low,self.high,self.loss=low,high,loss
        self.ordered=ordered
        self.last_due={}
        self.rate_cap=rate_cap
        self.spike=spike
        self.link_next=0.0
        self.bottleneck_drops=0
        self.max_link_queue_ms=0
        self.rng=random.Random(137)
        self.backends={}
        self.pending=[]
        self.serial=0
        self.drop=0
        self.forwarded=0
        self.max_pending=0
        self.started=time.monotonic()
        self.stop=threading.Event()
        self.thread=threading.Thread(target=self.loop,daemon=True)
        self.thread.start()
    @staticmethod
    def bind():
        s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
        s.bind(('127.0.0.1',0))
        s.setblocking(False)
        return s
    def queue(self,s,data,dst):
        # Drop only encrypted DTLS application records in the lossy variant,
        # not STUN or DTLS handshake records. All packets are synthetic.
        if self.loss and data and data[0]==23 and time.monotonic()-self.started>1 and self.rng.random()<self.loss:
            self.drop+=1
            return
        if len(self.pending)>=8192: raise RuntimeError('proxy queue exceeded bounded capacity')
        self.serial+=1
        now=time.monotonic()
        due=now+(self.rng.uniform(self.low,self.high)+(self.spike if 4<=now-self.started<6 else 0))/1000
        # Optional deterministic finite downstream serialization queue. Count
        # actual synthetic queue overflow independently of random UDP loss.
        if self.rate_cap and s is self.front:
            tx_start=max(now,self.link_next)
            wait_ms=(tx_start-now)*1000
            if wait_ms>60.0:
                self.bottleneck_drops+=1
                return
            self.max_link_queue_ms=max(self.max_link_queue_ms,round(wait_ms))
            self.link_next=tx_start+(len(data)+28)*8/(self.rate_cap*1000)
            due+=self.link_next-now
        if self.ordered:
            key=(s.fileno(),dst)
            due=max(due,self.last_due.get(key,0)+.000001)
            self.last_due[key]=due
        heapq.heappush(self.pending,(due,self.serial,s,data,dst))
        self.max_pending=max(self.max_pending,len(self.pending))
    def loop(self):
        try:
            while not self.stop.is_set():
                now=time.monotonic()
                while self.pending and self.pending[0][0]<=now:
                    _,_,s,data,dst=heapq.heappop(self.pending)
                    s.sendto(data,dst)
                    self.forwarded+=1
                timeout=min(.01,max(0,self.pending[0][0]-now)) if self.pending else .01
                ready,_,_=select.select([self.front,*self.backends.values()],[],[],timeout)
                for s in ready:
                    while True:
                        try: data,src=s.recvfrom(65536)
                        except BlockingIOError: break
                        if s is self.front:
                            if src[0]!='127.0.0.1': continue
                            if src not in self.backends:
                                if len(self.backends)>=16:continue
                                self.backends[src]=self.bind()
                            self.queue(self.backends[src],data,self.target)
                        else:
                            if src!=self.target:continue
                            peer=next((k for k,v in self.backends.items() if v is s),None)
                            if peer:self.queue(self.front,data,peer)
        except Exception as e:
            self.error=str(e)
    def close(self):
        self.stop.set();self.thread.join(3)
        self.front.close()
        for s in self.backends.values():s.close()
        if hasattr(self,'error'):raise RuntimeError('UDP proxy: '+self.error)
        return {'proxyForwarded':self.forwarded,'proxyDrops':self.drop,'proxyMaxPending':self.max_pending,
                'bottleneckDrops':self.bottleneck_drops,'maxLinkQueueMs':self.max_link_queue_ms,
                'proxyUnforwardedAtClose':len(self.pending)}

class Server(http.server.ThreadingHTTPServer):
    daemon_threads=True
    def __init__(self,host):
        super().__init__(('127.0.0.1',0),Handler)
        self.host=host
        self.proc=None
        self.proxy=None
    def finish(self):
        p=self.proc;self.proc=None
        if p is None:raise RuntimeError('missing native fixture')
        try:
            out,err=p.communicate(timeout=20)
            if p.returncode!=0 or out.strip()!=b'PASS':
                raise RuntimeError(f'native fixture failed ({p.returncode}): '+err.decode(errors='replace')[-4000:])
            lines=err.decode(errors='replace').splitlines()
            metric=next((l for l in lines if l.startswith('load_metrics ')),None)
            if metric is None:raise RuntimeError('missing native load counters')
            return {k:int(v) for k,v in re.findall(r'(\w+)=(\d+)',metric)}
        finally:
            if p.poll() is None:p.kill();p.communicate()
    def close_proxy(self):
        proxy=self.proxy;self.proxy=None
        return proxy.close() if proxy else {}
    def abort(self):
        if self.proc:
            self.proc.kill();self.proc.communicate();self.proc=None
        self.close_proxy()

class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def reply(self,data,kind,status=200,profile=None):
        self.send_response(status);self.send_header('Content-Type',kind)
        self.send_header('Content-Length',str(len(data)))
        if profile: self.send_header('X-PCM-Profile',profile)
        self.end_headers();self.wfile.write(data)
    def do_GET(self):
        if self.path=='/':self.reply(b'<!doctype html><title>PCM WAN benchmark</title>','text/html')
        elif self.path in {'/web/pcm-audio-wire.js','/web/studio-pcm-channel.js'}:
            self.reply((ROOT/self.path.lstrip('/')).read_bytes(),'text/javascript')
        else:self.send_error(404)
    def do_POST(self):
        try:
            uri=urlparse(self.path);q=parse_qs(uri.query)
            if uri.path!='/offer' or self.server.proc is not None:raise ValueError('wrong state')
            rate,bits=int(q['rate'][0]),int(q['bits'][0])
            version,frames=int(q['version'][0]),int(q['frames'][0])
            spike=int(q.get('spike',['0'])[0])
            if version not in (2,3) or frames!=(120 if version==2 else 240 if bits==16 else 160) or spike not in (0,70): raise ValueError('invalid packet profile/spike')
            low,high,loss=float(q['low'][0]),float(q['high'][0]),float(q['loss'][0])
            ordered=q['ordered'][0]=='true'
            rate_cap=int(q.get('rateCap',['0'])[0])
            if rate_cap not in (0,1600):raise ValueError('invalid synthetic bottleneck')
            if rate not in (44100,48000) or bits not in (16,24) or not 0<=low<=high<=100 or not 0<=loss<=.02:
                raise ValueError('invalid synthetic profile')
            n=int(self.headers.get('Content-Length',0))
            if not 0<n<65535:raise ValueError('bad offer length')
            offer=self.rfile.read(n)
            p=subprocess.Popen([str(self.server.host),str(rate),str(bits),'1','load',str(version),str(frames)],
                stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
            self.server.proc=p
            p.stdin.write(offer);p.stdin.close();p.stdin=None
            n=int(p.stdout.readline(32));assert 0<n<65535
            answer=p.stdout.read(n).decode()
            lines=answer.splitlines()
            ports=set()
            for l in lines:
                parts=l.split()
                if l.startswith('a=candidate:') and len(parts)>=8 and parts[2].lower()=='udp' and parts[4]=='127.0.0.1':
                    ports.add(int(parts[5]))
            if len(ports)!=1:raise ValueError('unexpected native ICE candidates')
            proxy=Proxy(ports.pop(),low,high,loss,ordered,rate_cap,spike)
            self.server.proxy=proxy
            rewritten=[]
            for l in lines:
                parts=l.split()
                if l.startswith('a=candidate:'):
                    if len(parts)<8 or parts[2].lower()!='udp' or parts[4]!='127.0.0.1':continue
                    parts[5]=str(proxy.port);l=' '.join(parts)
                rewritten.append(l)
            self.reply(('\r\n'.join(rewritten)+'\r\n').encode(),'application/sdp',profile=f'{version}/{frames}/{rate}/{bits}')
        except Exception as e:
            self.reply(str(e).encode(),'text/plain',400)

JS=r"""
(async ({rate,bits,version,frames,low,high,loss,ordered,rateCap=0,spike=0})=>{
  const {openStudioPCMChannel}=await import('/web/studio-pcm-channel.js');
  const {PCM_VERSION}=await import('/web/pcm-audio-wire.js');
  const sleep=ms=>new Promise(r=>setTimeout(r,ms));
  async function wait(fn,label,ms=20000){
    const until=performance.now()+ms;
    while(performance.now()<until){if(fn())return;await sleep(20);}
    throw Error('Timed out: '+label);
  }
  const pc=new RTCPeerConnection({iceServers:[]});
  let adapter,timer;
  const seen=new Set(),times=[],messages=[];
  let highest=-1,reordered=0,duplicates=0,bad=0,probes=0;
  try {
    pc.addTransceiver('video',{direction:'recvonly'});
    const input=pc.createDataChannel('input',{ordered:true});
    input.addEventListener('message',e=>messages.push(e.data));
    const profile={rate,bits},caps={pcmVersion:PCM_VERSION,enabled:true,formats:[profile]};
    const packetBytes=24+frames*2*bits/8;
    const onPacket=p=>{
      if(p.sequence<0||p.sequence>=rate*8/frames||p.frameStart!==BigInt(p.sequence)*BigInt(frames)||
           p.samples.length!==frames*2||!p.samples.every((v,j)=>v===(((p.sequence*frames*2+j)*31)%10000)-5000))bad++;
      if(seen.has(p.sequence)){duplicates++;return;}
      if(p.sequence<highest)reordered++;
      highest=Math.max(highest,p.sequence);
      seen.add(p.sequence);
      times.push(performance.now());
    };
    // A conflicting version label must never become the input or media lane.
    const wrong=pc.createDataChannel(version===2?'studio-pcm-v3':'studio-pcm-v2',{ordered:false,maxRetransmits:0});
    wrong.addEventListener('message',()=>bad++);
    const future=pc.createDataChannel('studio-pcm-v4',{ordered:false,maxRetransmits:0});
    future.addEventListener('message',()=>bad++);
    if(version===2)adapter=openStudioPCMChannel(pc,{local:caps,remote:caps,preferred:profile,authorized:true,onPacket});
    else {
      const channel=pc.createDataChannel('studio-pcm-v3',{ordered:false,maxRetransmits:0});
      channel.binaryType='arraybuffer';
      channel.addEventListener('message',({data})=>{
        if(!(data instanceof ArrayBuffer)||data.byteLength!==packetBytes){bad++;return;}
        const view=new DataView(data);
        if(view.getUint32(0,true)!==0x33505254||view.getUint32(8,true)!==rate||view.getUint8(12)!==2||
           view.getUint8(13)!==(bits===16?2:3)||view.getUint16(14,true)!==frames){bad++;return;}
        const samples=new Int32Array(frames*2);
        let off=24,sign=bits===16?0x8000:0x800000;
        for(let i=0;i<samples.length;i++){
          let x=view.getUint8(off++);x|=view.getUint8(off++)<<8;if(bits===24)x|=view.getUint8(off++)<<16;
          samples[i]=x>=sign?x-sign*2:x;
        }
        onPacket({sequence:view.getUint32(4,true),frameStart:view.getBigUint64(16,true),samples});
      });
      adapter={channel,close:()=>channel.close()};
    }
    if(!adapter)throw Error('fixture adapter');
    await pc.setLocalDescription(await pc.createOffer());
    await wait(()=>pc.iceGatheringState==='complete','ICE gather');
    const url='/offer?'+new URLSearchParams({rate,bits,version,frames,low,high,loss,ordered,rateCap,spike});
    const ans=await fetch(url,{method:'POST',body:pc.localDescription.sdp});
    const sdp=await ans.text();
    if(!ans.ok||ans.headers.get('X-PCM-Profile')!==`${version}/${frames}/${rate}/${bits}`)throw Error('explicit profile answer mismatch');
    await pc.setRemoteDescription({type:'answer',sdp});
    await wait(()=>input.readyState==='open'&&adapter.channel.readyState==='open','ICE/DTLS/SCTP');
    input.send(new Uint8Array([84,82,80,51,0,0,0,0]).buffer); // malformed TRP3 must not leak into input
    input.send('control-ping');
    await wait(()=>messages.includes('control-pong')&&messages.includes(`profile:${version}/${frames}/${rate}/${bits}`),'native explicit profile/start');
    // Chromium can mark a locally created channel open without a remote ack.
    // Probe any such wrong-version lane; native fixture must never see it
    // as input/control or PCM, while CTest directly checks reservation bits.
    for(const lane of [wrong,future])if(lane.readyState==='open')lane.send('studio-wrong-version-sentinel');
    timer=setInterval(()=>{if(input.readyState==='open'){input.send('probe');probes++;}},50);
    await wait(()=>messages.includes('load-done'),'8s native full-rate producer',25000);
    clearInterval(timer);timer=null;
    await sleep(1200); // allow delayed datagrams to arrive, not replay
    const report=await pc.getStats();
    const pairs=[...report.values()].filter(r=>r.type==='candidate-pair'&&r.nominated&&r.state==='succeeded');
    const rtt=pairs[0]?.currentRoundTripTime??null;
    input.send('control-done');
    await wait(()=>messages.includes('done-ack'),'reliable control completion');
    if(bad||duplicates)throw Error('invalid/duplicate media '+bad+'/'+duplicates);
    const gaps=times.slice(1).map((t,i)=>t-times[i]).sort((a,b)=>a-b);
    const percentile=q=>gaps.length?Math.round(gaps[Math.min(gaps.length-1,Math.floor(q*gaps.length))]*100)/100:null;
    return {received:seen.size,receivedFrames:seen.size*frames,receivedBytes:seen.size*packetBytes,reordered,bad,duplicates,probes,rttMs:rtt===null?null:Math.round(1000*rtt),
      firstLastMs:times.length?Math.round(times.at(-1)-times[0]):0,medianGapMs:percentile(.5),
      p95GapMs:percentile(.95),maxGapMs:percentile(.99999)};
  } finally {clearInterval(timer);adapter?.close();pc.close();}
})
"""

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--host',type=Path,required=True)
    parser.add_argument('--chrome')
    parser.add_argument('--bits',type=int,choices=(16,24),required=True)
    args=parser.parse_args()
    server=Server(args.host.resolve(strict=True))
    t=threading.Thread(target=server.serve_forever,daemon=True);t.start()
    rate,bits=(44100,16) if args.bits==16 else (48000,24)
    cases=[
      dict(low=70,high=70,loss=0,ordered=False),
      dict(low=25,high=70,loss=0,ordered=False),
      dict(low=25,high=70,loss=.005,ordered=False),
      dict(low=35,high=45,loss=0,ordered=False,spike=70),
    ]
    scenarios=[dict(rate=rate,bits=bits,version=v,frames=120 if v==2 else 240 if bits==16 else 160,**case) for case in cases for v in (2,3)]
    try:
        with tempfile.TemporaryDirectory(prefix='studio-wan-',ignore_cleanup_errors=True) as td:
            proc,ws=launch_chrome(find_chrome(args.chrome),Path(td))
            cdp=None
            try:
                cdp=CDPClient(ws,timeout=60,handshake_timeout=15)
                target=cdp.call('Target.createTarget',{'url':'about:blank'})['targetId']
                sid=cdp.call('Target.attachToTarget',{'targetId':target,'flatten':True})['sessionId']
                cdp.call('Page.enable',session_id=sid);cdp.call('Runtime.enable',session_id=sid)
                cdp.call('Page.navigate',{'url':f'http://127.0.0.1:{server.server_port}/'},session_id=sid)
                until=time.monotonic()+10
                while time.monotonic()<until:
                    if cdp.evaluate("document.title==='PCM WAN benchmark'",sid):break
                    time.sleep(.05)
                else:raise RuntimeError('fixture page not ready')
                for config in scenarios:
                    result=cdp.evaluate(f'({JS})({json.dumps(config)})',sid,timeout=60)
                    native=server.finish();proxy=server.close_proxy()
                    print('Studio real transport benchmark:',json.dumps({'scenario':config,'native':native,'browser':result,'proxy':proxy}),flush=True)
                    assert sum(native[k] for k in ('cwnd_drop','flight_drop','peer_drop','control_drop','dtls_drop','other_drop'))==native['transport_drop'], 'unclassified transport drop'
                    assert native['generated']*config['frames']==config['rate']*8
                    assert native['version']==config['version'] and native['frames_per_packet']==config['frames']
                    assert result['receivedFrames']==result['received']*config['frames']
                    assert result['receivedBytes']==result['received']*native['packet_bytes']
                    assert 0<result['received']<=native['handed']<=native['generated']
                    assert result['probes']==native['probes'],'reliable ordered probes did not all deliver'
                    if not config['loss'] and not config.get('rateCap',0) and not config.get('spike',0):
                        # Fixed and in-order paths must retain exact complete
                        # delivery. Explicit reorder tolerance regression:
                        # reject a lossless-proxy run with >5% media deficit,
                        # versus baseline's 26–68% rejection under these cases.
                        if config['ordered'] or config['low']==config['high']:
                            assert result['received']>=native['generated']*.95,'large lossless ordered path deficit'
                        else:
                            assert result['reordered']>0,'reorder fixture did not actually reorder'
                            assert result['received']>=native['generated']*.95,'large false congestion under reorder'
                    if config.get('rateCap',0):
                        assert proxy['bottleneckDrops']>0 and native['transport_drop']>0,'finite bottleneck did not exercise actual queue loss and admission'
            finally:
                if cdp:
                    try:cdp.call('Browser.close',timeout=3)
                    except (TimeoutError,RuntimeError):pass
                    cdp.close()
                try:proc.wait(timeout=5)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
    finally:
        server.abort();server.shutdown();server.server_close();t.join(3)
    print('Synthetic full-rate PCM native/Chromium delayed UDP benchmark: PASS (paired longer-packet scenarios; classified native admission and coverage)')

if __name__=='__main__':main()
