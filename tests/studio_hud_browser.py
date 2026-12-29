#!/usr/bin/env python3
"""Actual browser overlay/DOM with synthetic RTC stats and host route records.
No remote capture, Tailscale service, actual media, or network path invented.
"""
from __future__ import annotations
import argparse
import functools
import http.server
import json
import re
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from e2e.smoke.cdp import CDPClient
from e2e.smoke.web_harness import find_chrome, launch_chrome
ROOT=Path(__file__).resolve().parent.parent

JS=r"""
(async () => {
  const {initOverlay}=await import('/overlay.js');
  const realFetch=window.fetch.bind(window), realInterval=window.setInterval.bind(window);
  const realNow=Date.now, sleep=ms=>new Promise(r=>setTimeout(r,ms));
  let now=realNow(),current=null,scenario,prefs,ticks=0,pathPolls=0,toasts=[];
  Date.now=()=>now;
  // Advance the actual one-second HUD sampling logic deterministically in
  // a disposable browser; the synthetic RTC clock advances one second/tick.
  window.setInterval=(cb,ms,...args)=>realInterval(cb,Math.min(ms,25),...args);
  window.fetch=async (input,init)=>{
    const path=new URL(typeof input==='string'?input:input.url,location.href).pathname;
    if(path.startsWith('/api/sessions/')&&path.endsWith('/stats')){
      const index=pathPolls++;
      const paths=scenario.paths;
      const observed=paths[Math.min(index,paths.length-1)];
      if(scenario.delayedFirst&&index===0)await sleep(220);
      return new Response(JSON.stringify(observed===null?{error:'fixture path unavailable'}:
        {networkPath:observed,framesEncoded:1}),{status:observed===null?500:200,headers:{'Content-Type':'application/json'}});
    }
    return realFetch(input,init);
  };
  const transfer={hasActionToast:()=>false,showToast:(message,options)=>toasts.push({message,action:options.actionLabel??null})};
  const overlay=initOverlay({getHost:()=>({}),getPrefs:()=>prefs,getPanels:()=>({}),getTransfer:()=>transfer,
    getCurrent:()=>current,reveal:()=>{},load:async()=>{}});
  const run=async s=>{
    scenario=s;prefs={hud:true,dataSaver:s.dataSaver!==false};ticks=0;pathPolls=0;toasts=[];
    current={id:'synthetic-'+s.name,pc:{connectionState:'connected',getStats:async()=>{
      ++ticks;now+=1000;
      const stats=new Map([['video',{type:'inbound-rtp',kind:'video',codecId:'codec',
        timestamp:now,bytesReceived:ticks*s.recv*1000,packetsReceived:ticks*s.recv,
        packetsLost:ticks*s.lost,framesDropped:ticks*s.drops,framesPerSecond:s.fps}],
        ['codec',{type:'codec',mimeType:'video/H264'}]]);
      if(s.rtt!==null)stats.set('pair',{type:'candidate-pair',nominated:true,state:'succeeded',currentRoundTripTime:s.rtt/1000});
      return stats;
    }}};
    overlay.refreshHud();
    const deadline=performance.now()+5000;
    while(ticks<14&&performance.now()<deadline)await sleep(15);
    if(ticks<14)throw Error('HUD fixture timed out '+s.name);
    await sleep(20);
    const result={name:s.name,text:document.getElementById('statsHudText').textContent,
      dot:document.getElementById('statsHudDot').className,
      bar:document.getElementById('revealBar').dataset.net??null,
      relay:document.getElementById('revealBar').dataset.relay??null,
      toasts:[...toasts],pathPolls};
    current=null;overlay.refreshHud();
    return result;
  };
  const common={fps:30,rtt:108,recv:80,lost:0,drops:0};
  try {
    const scenarios=[
      {...common,name:'idle',fps:4,recv:4,paths:['direct']},
      {...common,name:'direct-loss',lost:6,paths:['direct']},
      {...common,name:'derp-loss',lost:6,paths:['relay:hel']},
      {...common,name:'peer-relay-loss',lost:6,paths:['peer-relay']},
      {...common,name:'unknown-rtt',rtt:250,paths:['']},
      {...common,name:'render',fps:4,drops:6,paths:['direct']},
      {...common,name:'idle-no-stats',fps:3,recv:3,rtt:null,paths:['']},
      {...common,name:'route-transition',lost:6,paths:['relay:hel','direct']},
      {...common,name:'stale-reply',lost:6,paths:['relay:hel','direct'],delayedFirst:true},
      {...common,name:'failed-path-refresh',lost:6,paths:['relay:hel',null]},
      {...common,name:'datasaver-action',rtt:250,paths:['direct'],dataSaver:false},
    ];
    const out=[];
    for(const s of scenarios)out.push(await run(s));
    return out;
  } finally {current=null;window.fetch=realFetch;window.setInterval=realInterval;Date.now=realNow;}
})()
"""


ADVANCED_JS=r"""
(async()=>{
  const {renderStreamPanel}=await import('/panel-stream.js');
  const realFetch=window.fetch.bind(window);
  let current={id:'adv-one',pc:{connectionState:'connected',getStats:async()=>new Map()}},
      path='relay:hel',tick,delay=null;
  const panel=document.createElement('dialog'),content=document.createElement('div');
  panel.append(content);document.body.append(panel);panel.show();
  const wait=async(pred,name)=>{
    const end=performance.now()+4000;
    while(!pred()&&performance.now()<end)await new Promise(r=>setTimeout(r,20));
    if(!pred())throw Error('Advanced fixture '+name);
  };
  window.fetch=async(input,init)=>{
    const url=new URL(typeof input==='string'?input:input.url,location.href);
    if(url.pathname.startsWith('/api/sessions/')&&url.pathname.endsWith('/stats')){
      const sampled=path,hold=delay;
      if(hold)await hold;
      return new Response(JSON.stringify(sampled===null?{error:'fixture unavailable'}:
        {networkPath:sampled,framesEncoded:1,totalEncodeTime:0.01}),{status:sampled===null?500:200,
        headers:{'Content-Type':'application/json'}});
    }
    return realFetch(input,init);
  };
  const prefs={audio:true,audioProfile:'opus',hud:false};
  const stream=renderStreamPanel({panel,content,touchViewer:false,input:{},
    getHost:()=>({platform:'windows'}),getPrefs:()=>prefs,getCurrent:()=>current,
    getSwapCtrlCmd:()=>false,setSwapCtrlCmd:()=>{},save:()=>{},setDataSaver:()=>{},
    selectAudioProfile:async()=>true,selectStudioBuffer:async()=>true,startStudioPCM:async()=>true,
    refreshHud:()=>{},closePanel:()=>{},subscribeRtcStats:cb=>{tick=cb;return()=>{tick=null;}},getLatestRtcStats:()=>null});
  const details=content.querySelector('details');
  const connection=[...content.querySelectorAll('dt')].find(x=>x.textContent==='Connection').nextElementSibling;
  const fix=content.querySelector('.relay-fix-row');
  const report=()=>tick?.(current,new Map());
  const out=[];
  const snap=name=>out.push({name,path:connection.textContent,fixHidden:fix.hidden});
  try {
    details.open=true;
    await wait(()=>connection.textContent.includes('DERP (hel)')&&!fix.hidden,'confirmed relay');
    snap('relay');
    path='direct';report();
    await wait(()=>connection.textContent.includes('Direct')&&fix.hidden,'direct');
    snap('direct');
    path='relay:hel';report();
    await wait(()=>connection.textContent.includes('DERP (hel)')&&!fix.hidden,'relay again');
    path=null;report();
    await wait(()=>connection.textContent.includes('Path unknown')&&fix.hidden,'refresh failure');
    snap('failed-refresh');
    path='relay:hel';report();
    await wait(()=>connection.textContent.includes('DERP (hel)')&&!fix.hidden,'old relay');
    let release;delay=new Promise(r=>{release=r;});
    report();
    current={id:'adv-two',pc:{connectionState:'connected',getStats:async()=>new Map()}};
    report();await wait(()=>connection.textContent.includes('Path unknown')&&fix.hidden,'new session clears stale path');
    release();delay=null;
    await new Promise(r=>setTimeout(r,80));
    if(!fix.hidden||connection.textContent.includes('DERP'))throw Error('stale path revived');
    snap('stale-session');
    path='direct';report();
    await wait(()=>connection.textContent.includes('Direct')&&fix.hidden,'fresh session direct');
    snap('new-direct');
    return out;
  }finally{stream.dispose();panel.remove();window.fetch=realFetch;}
})()
"""

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--web-dir',type=Path,default=ROOT/'web')
    parser.add_argument('--chrome')
    args=parser.parse_args()
    web=args.web_dir.resolve(strict=True)
    # Use the actual viewer DOM and imported production overlay code. Omit
    # boot/app scripts and preload links to avoid real session signaling.
    html=(web/'index.html').read_text(encoding='utf-8')
    html=re.sub(r'<script\b[^>]*>.*?</script>', '', html, flags=re.I|re.S)
    html=re.sub(r'<link\b[^>]*rel=["\']modulepreload["\'][^>]*>', '', html, flags=re.I|re.S)
    class Handler(http.server.SimpleHTTPRequestHandler):
        def log_message(self,*args):pass
        def do_GET(self):
            if self.path=='/fixture':
                body=html.encode()
                self.send_response(200);self.send_header('Content-Type','text/html; charset=utf-8')
                self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
            else:super().do_GET()
    server=http.server.ThreadingHTTPServer(('127.0.0.1',0),functools.partial(Handler,directory=str(web)))
    thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
    try:
        with tempfile.TemporaryDirectory(prefix='studio-hud-',ignore_cleanup_errors=True) as td:
            proc,ws=launch_chrome(find_chrome(args.chrome),Path(td))
            cdp=None
            try:
                cdp=CDPClient(ws,timeout=25,handshake_timeout=15)
                target=cdp.call('Target.createTarget',{'url':'about:blank'})['targetId']
                sid=cdp.call('Target.attachToTarget',{'targetId':target,'flatten':True})['sessionId']
                cdp.call('Page.enable',session_id=sid);cdp.call('Runtime.enable',session_id=sid)
                cdp.call('Page.navigate',{'url':f'http://127.0.0.1:{server.server_port}/fixture'},session_id=sid)
                until=time.monotonic()+10
                while time.monotonic()<until:
                    if cdp.evaluate("document.readyState==='complete'&&!!document.getElementById('statsHud')",sid):break
                    time.sleep(.05)
                else:raise RuntimeError('fixture page not ready')
                rows=cdp.evaluate(JS,sid,timeout=25)
                print('Actual browser HUD cases:',json.dumps(rows),flush=True)
                cases={r['name']:r for r in rows}
                def check(name,dot,label,toast=None,bar=None,relay=None):
                    r=cases[name]
                    assert r['dot']==dot,(name,r)
                    assert label in r['text'],(name,r)
                    assert r['bar']==bar and r['relay']==relay,(name,r)
                    assert r['pathPolls']>=2,(name,r)
                    if toast is None:assert not r['toasts'],(name,r)
                    else:assert len(r['toasts'])==1 and toast in r['toasts'][0]['message'],(name,r)
                check('idle','hudDot ok','4 fps · 108 ms · Direct')
                check('direct-loss','hudDot err','Direct','Slow direct connection',bar='err')
                check('derp-loss','hudDot err','DERP (hel)','Check relay',bar='err',relay='true')
                check('peer-relay-loss','hudDot err','Peer relay','Check relay',bar='err',relay='true')
                check('unknown-rtt','hudDot warn','Path unknown','Path unknown',bar='warn')
                check('render','hudDot warn','6 frame drops','Video frame drops')
                check('idle-no-stats','hudDot','Path unknown')
                check('route-transition','hudDot err','Direct','Slow direct connection',bar='err')
                check('stale-reply','hudDot err','Direct','Slow direct connection',bar='err')
                check('failed-path-refresh','hudDot err','Path unknown','Path unknown',bar='err')
                check('datasaver-action','hudDot warn','Direct','Slow connection',bar='warn')
                assert cases['datasaver-action']['toasts'][0]['action']=='Data Saver'
                for name,r in cases.items():
                    if name not in ('derp-loss','peer-relay-loss'):
                        assert all('Check relay' not in t['message'] for t in r['toasts']),(name,r)
                advanced=cdp.evaluate(ADVANCED_JS,sid,timeout=25)
                print('Actual browser Advanced network cases:',json.dumps(advanced),flush=True)
                assert [r['name'] for r in advanced]==['relay','direct','failed-refresh','stale-session','new-direct'],advanced
                assert [r['fixHidden'] for r in advanced]==[False,True,True,True,True],advanced
            finally:
                if cdp:
                    try:cdp.call('Browser.close',timeout=3)
                    except (TimeoutError,RuntimeError):pass
                    cdp.close()
                try:proc.wait(timeout=5)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
    finally:server.shutdown();server.server_close();thread.join(3)

if __name__=='__main__':main()
