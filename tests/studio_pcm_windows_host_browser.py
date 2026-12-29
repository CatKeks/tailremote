#!/usr/bin/env python3
"""Real Windows Host.cpp HTTP fixture + bundled production Chrome viewer.

Tests the local-only consent gate and actual viewer quality selector, including
user's audio=false -> Sound enabled -> new PCM offer case. Uses a
fresh loopback-only process, temporary local key and actual production /api
routes/DTLS/SCTP with the packaged viewer. No user devices, drivers, settings,
mic permissions or synthesized audio. Native CI may have no audio endpoint:
that is separately reported, not evidence of physical capture.
"""
from __future__ import annotations

import argparse
import json
import http.server
import os
from pathlib import Path
import queue
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
import zipfile

from e2e.smoke.cdp import CDPClient
from e2e.smoke.web_harness import find_chrome, launch_chrome, open_cdp_target

PROF = {"version": 2, "rate": 48000, "bits": 24}
LONG = {"version": 3, "rate": 44100, "bits": 16, "frames": 240}
PROBE = r"""
(() => {
  const x = window.__studioHostTest = {offers:[], starts:[], audioRenegotiations:0, channels:[],buffers:[],resumes:[],contexts:[],readyProbes:[],deletes:[],gapModes:[],gapModeRequests:[],gapModeAcks:[]};
  const realFetch=window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const path=new URL(typeof input==='string'?input:input.url,location.href).pathname;
    const method=init?.method || (typeof input!=='string'&&input.method) || 'GET';
    const result=await realFetch(input, init);
    if(method==='POST' && path==='/api/offer') {
      const offer=JSON.parse(init.body);
      x.lastFixtureOffer=offer; // ephemeral synthetic SDP, never printed
      const ack=await result.clone().json();
      x.offers.push({audio:offer.audio,requested:offer.studioPCM??null,selected:ack.studioPCM??null,
                     sid:ack.sessionID,status:result.status,audioLine:typeof ack.sdp==='string'&&ack.sdp.includes('\nm=audio ')});
    } else if (method==='POST' && path.endsWith('/studio')) {
      const body=JSON.parse(init.body);
      const response=await result.clone().json();
      x.starts.push({start:body.start,status:result.status,active:response.active??null,
                     sid:decodeURIComponent(path.split('/')[3])});
    } else if (method==='GET' && path.endsWith('/stats') && result.ok) {
      const row=(await result.clone().json()).studioPCM;
      if(row)x.readyProbes.push({sid:decodeURIComponent(path.split('/')[3]),txReady:row.txReady===true,revoked:row.revoked===true});
    } else if (method==='DELETE' && path.startsWith('/api/sessions/')) {
      x.deletes.push({sid:decodeURIComponent(path.split('/')[3]),status:result.status});
    } else if (method==='POST' && path.endsWith('/audio')) {
      x.audioRenegotiations++;
    }
    return result;
  };
  const RealAudioContext=window.AudioContext;
  if(RealAudioContext)window.AudioContext=class extends RealAudioContext {
    constructor(opts){
      super(opts);this.__fixtureContext=x.contexts.length;
      x.contexts.push({id:this.__fixtureContext,rate:this.sampleRate,activation:navigator.userActivation?.isActive===true});
    }
    resume(){
      x.resumes.push({id:this.__fixtureContext,activation:navigator.userActivation?.isActive===true});
      return super.resume();
    }
  };
  const RealAudioWorkletNode=window.AudioWorkletNode;
  if(RealAudioWorkletNode) window.AudioWorkletNode=class extends RealAudioWorkletNode {
    constructor(ctx,name,opts) {
      super(ctx,name,opts);
      if(name==='studio-pcm-playout') {
        const {target,maxTarget,capacity,adaptiveStep}=opts?.processorOptions??{};
        x.buffers.push({target,maxTarget,capacity,adaptiveStep});
        x.gapModes.push(opts?.processorOptions?.concealment??null);
        const port=this.port,send=port.postMessage.bind(port);
        port.postMessage=(msg,...args)=>{
          if(msg?.type==='concealment')x.gapModeRequests.push(msg.mode);
          return send(msg,...args);
        };
        port.addEventListener('message',e=>{
          if(e.data?.type==='concealment')x.gapModeAcks.push(e.data.mode);
        });
      }
    }
  };
  const makeChannel=RTCPeerConnection.prototype.createDataChannel;
  RTCPeerConnection.prototype.createDataChannel=function(label,...args){
    const channel=makeChannel.call(this,label,...args);
    x.channels.push({pc:this,channel,label});
    return channel;
  };
})()
"""


class LocalFixtureProxy(http.server.ThreadingHTTPServer):
    """Loopback-only test forwarding with the fixture's ephemeral local key.

    CDP page request header overrides are not guaranteed to reach AudioWorklet
    module fetches. All traffic still traverses production host authorization
    and routes; this proxy is solely a test-side equivalent of an authorized
    local client, and no user credentials or external network access are used.
    """
    daemon_threads=True

    def __init__(self,target,key):
        super().__init__(("127.0.0.1",0),LocalFixtureHandler)
        self.target=target;self.key=key
        self.worklets=[]


class LocalFixtureHandler(http.server.BaseHTTPRequestHandler):
    server: LocalFixtureProxy
    protocol_version="HTTP/1.1"

    def log_message(self,*args): pass

    def forward(self):
        if not self.path.startswith("/") or self.path.startswith("//"):
            self.send_error(400);return
        n=int(self.headers.get("Content-Length","0"))
        body=self.rfile.read(n) if n else None
        headers={"X-TailRemote-Local":self.server.key}
        for name in ("Content-Type","Accept"):
            if name in self.headers: headers[name]=self.headers[name]
        if self.command not in ("GET","HEAD"):
            headers["Origin"]=self.server.target
            if body is None: body=b""
        req=urllib.request.Request(self.server.target+self.path,data=body,
                                   headers=headers,method=self.command)
        try:
            res=urllib.request.urlopen(req,timeout=25)
        except urllib.error.HTTPError as error:
            res=error
        try:
            data=res.read()
            if "worklet" in self.path:
                self.server.worklets.append((self.path.split("?")[0],res.status))
            self.send_response(res.status)
            for name,value in res.headers.items():
                if name.lower() not in ("content-length","connection","keep-alive","transfer-encoding","date","server"):
                    self.send_header(name,value)
            self.send_header("Content-Length",str(len(data)))
            self.end_headers()
            if self.command!="HEAD" and data: self.wfile.write(data)
        finally: res.close()

    do_GET=do_HEAD=do_POST=do_DELETE=forward


def wait_for(check, reason, timeout=20):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(0.1)
    raise RuntimeError(f"Timed out: {reason}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", type=Path, required=True)
    parser.add_argument("--portable-zip", type=Path, required=True)
    parser.add_argument("--chrome")
    args = parser.parse_args()
    hostexe = args.host.resolve(strict=True)
    chrome = find_chrome(args.chrome)
    with tempfile.TemporaryDirectory(prefix="studio-real-win-", ignore_cleanup_errors=True) as tmp:
        root = Path(tmp)
        stage = root / "portable"
        with zipfile.ZipFile(args.portable_zip.resolve(strict=True)) as archive:
            # Only the CI-generated portable archive is extracted here.
            archive.extractall(stage)
        web = stage / "TailRemote" / "Web"
        assert (web / "index.html").is_file()
        files = root / "files"; files.mkdir()
        keypath = root / "local.key"
        env = {k:v for k,v in os.environ.items() if not k.upper().startswith("TAILREMOTE_STUDIO_")}
        with (root / "host.log").open("w", encoding="utf-8") as log:
            host = subprocess.Popen([str(hostexe), str(web), str(files), str(keypath)],
                                    stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                    stderr=log, text=True, env=env)
            browser = None
            cdp = None
            proxy = None
            try:
                line = queue.Queue()
                threading.Thread(target=lambda:line.put(host.stdout.readline()),daemon=True).start()
                port = int(line.get(timeout=20).strip())
                key = keypath.read_text("utf-8").strip()
                assert len(key)==64
                url = f"http://127.0.0.1:{port}"
                def get(path):
                    req=urllib.request.Request(url+path,headers={"X-TailRemote-Local":key})
                    with urllib.request.urlopen(req,timeout=5) as res:
                        return json.load(res)
                def post(path,body):
                    req=urllib.request.Request(url+path,data=json.dumps(body).encode(),method="POST",
                        headers={"X-TailRemote-Local":key,"Origin":url,"Content-Type":"application/json"})
                    try: res=urllib.request.urlopen(req,timeout=10)
                    except urllib.error.HTTPError as error: res=error
                    with res: return res.status,json.load(res)
                status=get("/api/status")
                initial_audio_endpoints=get("/api/studio/audio-endpoints")
                assert initial_audio_endpoints["selected"]["id"]=="" and initial_audio_endpoints["captureInputsReadOnly"] is True
                assert status["audioRenderSelection"]=={"id":"","name":"","explicit":False}
                assert status.get("studioPCMAllowed") is False and "studioPCMVersion" not in status and "studioPCMLongVersion" not in status, "PCM must default off"
                display_ids=[d["id"] for d in status.get("displays",[]) if isinstance(d.get("id"),str)]
                assert display_ids, "Windows CI has no enumerated display; actual signaling test could not run"
                print("Windows fixture: default-deny PCM with local display available")
                profile=root / "chrome"; profile.mkdir()
                browser,ws=launch_chrome(chrome,profile)
                cdp=CDPClient(ws,timeout=35.0,handshake_timeout=15.0)
                _,sid=open_cdp_target(cdp)
                proxy=LocalFixtureProxy(url,key)
                threading.Thread(target=proxy.serve_forever,daemon=True).start()
                viewer_url=f"http://127.0.0.1:{proxy.server_port}"
                init=PROBE + "\nfor (const id of "+json.dumps(display_ids)+") localStorage.setItem('tailremote.display.'+id, JSON.stringify({audio:false,dataSaver:true}));"
                cdp.call("Page.addScriptToEvaluateOnNewDocument",{"source":init},session_id=sid)
                cdp.call("Page.navigate",{"url":viewer_url+"/?codec=h264"},session_id=sid)
                def ev(js,gesture=False):
                    return cdp.evaluate(js,sid,user_gesture=gesture,timeout=30)
                first=wait_for(lambda:ev("window.__studioHostTest?.offers?.[0]"),"muted initial offer")
                assert first["status"]==200 and first["audio"] is False
                assert first["requested"] is None and first["selected"] is None
                assert first["audioLine"] is False
                wait_for(lambda:ev("document.getElementById('sound')?.disabled===false && window.__studioHostTest.channels.some(c=>c.label==='input'&&c.channel.readyState==='open')"),"first connection ready")
                assert not get("/api/sessions/"+first["sid"]+"/stats").get("studioPCM")
                print("Muted initial offer: audio=false, no PCM request/ack, no selected host lane")
                # Authorize on the local host after the actual viewer has loaded.
                # The profile change must refresh status, not rely on stale cached capability.
                rc,body=post("/api/studio/pcm",{"enabled":True})
                assert rc==200 and body.get("enabled") is True
                assert get("/api/status").get("studioPCMVersion")==2
                assert get("/api/status").get("studioPCMLongVersion")==3
                assert get("/api/status").get("studioPCMReadyStatus") is True
                def stream_panel():
                    ev("if(!document.getElementById('panel').open)document.getElementById('qualityButton').click()")
                    wait_for(lambda:ev("!!document.getElementById('studioAudioProfile')"),"actual Stream audio quality selector")
                stream_panel()
                assert ev("Array.from(document.getElementById('studioAudioProfile').options).map(o=>o.value)") == ["opus","44100-16","44100-24","48000-16","48000-24","44100-16-long","44100-24-long","48000-16-long","48000-24-long"]
                assert ev("document.getElementById('studioAudioProfile').value")=="opus", "standard Opus default"
                assert ev("Array.from(document.getElementById('studioBufferMode').options).map(o=>o.value)") == ["low","balanced","robust"]
                assert ev("document.getElementById('studioBufferMode').value")=="balanced"
                ev("""(() => {const e=document.getElementById('studioBufferMode'); e.value='robust';
                        e.dispatchEvent(new Event('change',{bubbles:true}));})()""",True)
                wait_for(lambda:ev("document.getElementById('studioBufferMode').value==='robust'&&!document.getElementById('studioBufferMode').disabled"),"robust buffer preference saved")
                assert ev("window.__studioHostTest.offers.length") == 1, "PCM-only buffer setting disturbed Opus"
                ev("""(() => {const e=document.getElementById('studioAudioProfile'); e.value='48000-24';
                        e.dispatchEvent(new Event('change',{bubbles:true}));})()""",True)
                muted=wait_for(lambda:ev("window.__studioHostTest.offers[1]"),"explicit quality change reconnect while muted")
                assert muted["audio"] is False and muted["requested"] is None and muted["selected"] is None
                assert muted["sid"]!=first["sid"] and ev("!location.search.includes('studioPCM')")
                wait_for(lambda:ev("document.getElementById('sound')?.disabled===false && window.__studioHostTest.channels.some(c=>c.label==='input'&&c.channel.readyState==='open')"),"quality change connection ready")
                assert ev("window.__studioHostTest.starts.length")==0
                ev("if(document.getElementById('panel').open)document.getElementById('panel').close()")
                ev("document.getElementById('sound').click()",True)
                second=wait_for(lambda:ev("window.__studioHostTest.offers.find(o=>o.audio===true)"),
                                "Sound enable selects a fresh Studio offer, not legacy /audio")
                assert second["status"]==200, "new offer rejected"
                if second["requested"]!=PROF or second["selected"]!=PROF:
                    # Inspect reason from production UI before failing the test.
                    try:
                        ev("document.getElementById('qualityButton').click(); document.querySelector('#panel details').open=true;")
                        time.sleep(0.5)
                        print("Viewer diagnostic:",
                              ev("Array.from(document.querySelectorAll('#panel dt')).find(e=>e.textContent==='Studio PCM')?.nextElementSibling?.textContent"))
                    except Exception: pass
                    print("Worklet HTTP status:",proxy.worklets)
                    raise AssertionError("PCM offer/answer mismatch")
                assert second["audioLine"] is True, "Opus fallback missing from SDP"
                assert ev("window.__studioHostTest.buffers.at(-1)") == {"target":40,"maxTarget":56,"capacity":128,"adaptiveStep":4}, "chosen robust mode not passed to actual Worklet"
                assert second["sid"] not in (first["sid"],muted["sid"]), "expected distinct replacement session"
                assert ev("window.__studioHostTest.audioRenegotiations") == 0
                print("Sound enable: new audio=true offer, exact 48000/24 selection and fallback audio")
                def tx_ready():
                    try:
                        s=get("/api/sessions/"+second["sid"]+"/stats").get("studioPCM") or {}
                        return s if s.get("txReady") else None
                    except Exception:
                        return None
                hostdiag=wait_for(tx_ready,"real TX-only native SCTP channel readiness")
                assert hostdiag["captureRunning"] is False and hostdiag["revoked"] is False
                assert hostdiag["queued"]==0 and hostdiag["handed"]==0
                native_source_fields=("sourceFrames","sourceSilentFrames","idleGeneratedFrames","sourceBuffers","sourceDiscontinuities")
                assert all(hostdiag[k]==0 for k in native_source_fields)
                assert hostdiag["sourceIdle"] is False and hostdiag["sourceFailure"]==""
                print("Authenticated native source diagnostics are bounded counters; no capture before consent")
                assert ev("window.__studioHostTest.starts.length")==0
                print("Actual Windows TX-only lane ready via ICE/DTLS/DCEP, no capture or packets before gesture")
                # Changing PCM buffer during waiting/negotiation retires the
                # old lane and makes a new exact offer, not automatic capture.
                stream_panel()
                ev("""(() => {const e=document.getElementById('studioBufferMode'); e.value='low';
                         e.dispatchEvent(new Event('change',{bubbles:true}));})()""",True)
                old=second
                second=wait_for(lambda:ev("window.__studioHostTest.offers[3]"),"low buffer change reoffers")
                assert second["sid"]!=old["sid"] and second["requested"]==PROF and second["selected"]==PROF
                assert ev("window.__studioHostTest.buffers.at(-1)") == {"target":8,"maxTarget":24,"capacity":64,"adaptiveStep":4}, "chosen low mode not passed to actual Worklet"
                hostdiag=wait_for(tx_ready,"fresh low-mode native lane ready")
                assert not hostdiag["captureRunning"] and hostdiag["queued"]==0 and hostdiag["handed"]==0
                assert ev("window.__studioHostTest.starts.length")==0
                print("Actual packaged AudioWorklet receives selected robust and low bounded settings; buffer changes reconnect without capture")
                stream_panel()
                assert ev("document.getElementById('studioConcealment').value")== "strict"
                assert ev("window.__studioHostTest.gapModes.at(-1)")== "strict"
                counts_before=ev("(()=>{const x=window.__studioHostTest;return [x.offers.length,x.starts.length,x.channels.length,x.audioRenegotiations];})()")
                ev("""(() => {const e=document.getElementById('studioConcealment'); e.value='comfort';
                         e.dispatchEvent(new Event('change',{bubbles:true}));})()""",True)
                wait_for(lambda:ev("window.__studioHostTest.gapModeRequests.at(-1)==='comfort'"),"actual packaged gap mode posted without capture")
                time.sleep(0.3)
                assert ev("(()=>{const x=window.__studioHostTest;return [x.offers.length,x.starts.length,x.channels.length,x.audioRenegotiations];})()")==counts_before
                same=get("/api/sessions/"+second["sid"]+"/stats").get("studioPCM") or {}
                assert same.get("txReady") is True and not same.get("captureRunning") and same.get("queued")==0
                print("Optional missing-only smoothing posted locally; same native session, no offer/start/audio or device change")
                # Owner revocation must also invalidate negotiated but not-started epochs.
                # A subsequent local ON cannot authorize that old session.
                rc,body=post("/api/studio/pcm",{"enabled":False})
                assert rc==200 and body.get("enabled") is False
                assert "studioPCMVersion" not in get("/api/status") and "studioPCMLongVersion" not in get("/api/status")
                rc,body=post("/api/studio/pcm",{"enabled":True})
                assert rc==200 and body.get("enabled") is True
                rc,_=post("/api/sessions/"+second["sid"]+"/studio",{"start":True})
                assert rc==409, "old authorization epoch was resurrected"
                stream_panel()
                wait_for(lambda:ev("document.getElementById('studioAudioAction')?.textContent==='Retry PCM'"),"revoked viewer shows explicit retry")
                # Opening diagnostics, remote input and ordinary keydown are not
                # capture consent. Reauthorizing the local gate cannot revive
                # the old negotiated endpoint epoch.
                ev("document.getElementById('stage').dispatchEvent(new PointerEvent('pointerdown',{bubbles:true})); window.dispatchEvent(new KeyboardEvent('keydown',{key:'Shift'}))",True)
                ev("document.querySelector('#panel details').open=true")
                assert ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")==0
                old_id=second["sid"]
                resumes_before=ev("window.__studioHostTest.resumes.length")
                # A single actual user gesture reserves/resumes browser audio,
                # makes a fresh offer and starts only after exact acknowledgement
                # and connected DCEP. A repeated click while pending is ignored.
                ev("(()=>{const b=document.getElementById('studioAudioAction');b.click();b.click();})()",True)
                second=wait_for(lambda:ev("window.__studioHostTest.offers[4]"),"retry picks new authorized offer")
                assert second["sid"]!=old_id and second["requested"]==PROF and second["selected"]==PROF and second["audio"] is True
                start=wait_for(lambda:ev("window.__studioHostTest.starts.find(s=>s.start===true)"),"one-click retry authenticated Studio start",20)
                assert start["sid"]==second["sid"],"retry attempted capture on retired session"
                assert ev("window.__studioHostTest.readyProbes.some(p=>p.sid==="+json.dumps(second["sid"])+"&&p.txReady&&!p.revoked)")
                assert ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")==1
                assert ev("window.__studioHostTest.resumes.length")==resumes_before+1, "retry needed another AudioContext resume"
                assert ev("window.__studioHostTest.resumes.at(-1).activation===true"), "retry resume ran outside user activation"
                assert ev("window.__studioHostTest.gapModes.at(-1)")=="comfort", "explicit local gap preference not retained through retry"
                assert ev("window.__studioHostTest.channels.filter(c=>c.label==='studio-pcm-v2').at(-2).channel.readyState==='closed'")
                print("One-click v2 Retry: exact fresh offer, old data channel retired, one gesture resume, one native start; no second click")
                assert start["status"] in (200,409), "unexpected start response"
                if start["status"]==200:
                    assert start["active"] is True
                    def native_source_progress():
                        h=get("/api/sessions/"+second["sid"]+"/stats").get("studioPCM") or {}
                        return h if h.get("sourceFrames",0)>0 or h.get("idleGeneratedFrames",0)>0 else None
                    src=wait_for(native_source_progress,"active native capture source or paced idle silence")
                    assert src["sourceFrames"]>=src["sourceSilentFrames"] and src["sourceFailure"]==""
                    if src["sourceFrames"]==0:
                        assert src["sourceIdle"] is True and src["idleGeneratedFrames"]>0
                    print("Explicit /studio start accepted; actual source progress or paced silence observed (not physical audio verification)")
                else:
                    # No audio hardware is required for signaling. A particular
                    # WASAPI initialization refusal is acceptable on a runner.
                    assert start["active"] is None
                    h=get("/api/sessions/"+second["sid"]+"/stats").get("studioPCM") or {}
                    assert h.get("state")=="capture-init-failed", f"Unexpected host start state: {h.get('state')}"
                    assert h.get("captureRunning") is False
                    assert h.get("sourceFailure")=="capture-init-failed"
                    assert all(h.get(k)==0 for k in native_source_fields)
                    print("Explicit /studio correctly rejected by unavailable WASAPI capture; no idle zeros fabricated, physical output remains untested")
                # Exercise the actual user's Sound toggle after start/fallback.
                # If autoplay is blocking legacy Opus, enable it explicitly first.
                ev("document.getElementById('panel').close()")
                if not ev("document.getElementById('sound').getAttribute('aria-pressed')==='true'"):
                    ev("document.getElementById('sound').click()",True)
                wait_for(lambda:ev("document.getElementById('sound').getAttribute('aria-pressed')==='true'"),"audio enabled before mute")
                ev("document.getElementById('sound').click()",True)
                hard_muted="document.getElementById('sound').getAttribute('aria-pressed')==='false' && document.getElementById('screen').muted && (document.getElementById('screen').srcObject?.getAudioTracks().length||0)>0 && document.getElementById('screen').srcObject.getAudioTracks().every(t=>!t.enabled)"
                wait_for(lambda:ev(hard_muted),"explicit Sound OFF hard-mutes video and Opus track")
                time.sleep(0.5)
                assert ev(hard_muted), "late callback undid explicit mute"
                print("Sound OFF: video muted, Opus tracks disabled; no late UI transition unmutes")
                # Changing profile while muted reconnects without audio consent.
                stream_panel()
                ev("""(() => {const e=document.getElementById('studioAudioProfile'); e.value='44100-16';
                        e.dispatchEvent(new Event('change',{bubbles:true}));})()""",True)
                final=wait_for(lambda:ev("window.__studioHostTest.offers[5]"),"new muted quality preference")
                assert final["audio"] is False and final["requested"] is None and final["selected"] is None
                assert ev("!location.search.includes('studioPCM')")
                print("Windows local gate/default deny/revocation + real UI selector + TX-only transport + explicit consent/mute: PASS")
                # Switch explicitly to the distinct long-packet lane. Muting
                # does not authorize either v2 or v3 and cannot start capture.
                stream_panel()
                starts_before=ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")
                ev("""(() => {const e=document.getElementById('studioAudioProfile'); e.value='44100-16-long';
                        e.dispatchEvent(new Event('change',{bubbles:true}));})()""",True)
                long_muted=wait_for(lambda:ev("window.__studioHostTest.offers[6]"),"long PCM setting while muted")
                assert not long_muted["audio"] and long_muted["requested"] is None and long_muted["selected"] is None
                wait_for(lambda:ev("document.getElementById('sound')?.disabled===false"),"long setting connection ready")
                assert ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")==starts_before
                ev("if(document.getElementById('panel').open)document.getElementById('panel').close()")
                ev("document.getElementById('sound').click()",True)
                second=wait_for(lambda:ev("window.__studioHostTest.offers[7]"),"Sound enable explicitly selected v3 profile")
                assert second["audio"] is True and second["requested"]==LONG and second["selected"]==LONG and second["audioLine"] is True
                valid_offer=ev("window.__studioHostTest.lastFixtureOffer")
                assert ev("window.__studioHostTest.buffers.at(-1)") == {"target":4,"maxTarget":12,"capacity":32,"adaptiveStep":2}, "long packets must preserve duration of low buffer"
                hostdiag=wait_for(tx_ready,"explicit v3 native lane ready")
                assert all(hostdiag.get(k)==v for k,v in LONG.items()), "native diagnostics must report actual v3 packet format"
                assert not hostdiag["captureRunning"] and hostdiag["queued"]==0 and hostdiag["handed"]==0
                assert ev("window.__studioHostTest.channels.some(c=>c.label==='studio-pcm-v3'&&c.channel.readyState==='open')")
                assert ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")==starts_before
                stream_panel()
                wait_for(lambda:ev("document.getElementById('studioAudioAction')?.textContent==='Start PCM'&&!document.getElementById('studioAudioAction').disabled"),"new v3 explicit consent")
                ev("document.getElementById('studioAudioAction').click()",True)
                v3_start=wait_for(lambda:ev("window.__studioHostTest.starts.filter(s=>s.start===true)["+str(starts_before)+"]"),"explicit v3 start response",15)
                assert v3_start["status"] in (200,409), "unexpected v3 start response"
                if v3_start["status"]==200:
                    assert v3_start["active"] is True
                else:
                    h=get("/api/sessions/"+second["sid"]+"/stats").get("studioPCM") or {}
                    assert h.get("state")=="capture-init-failed" and not h.get("captureRunning")
                # Retry from a real capture refusal or revocation; owner gate
                # still has to approve precisely this new session. Denied
                # retry keeps ordinary Opus and the requested v3 preference.
                old_v3_id=second["sid"]
                rc,_=post("/api/studio/pcm",{"enabled":False});assert rc==200
                stream_panel()
                wait_for(lambda:ev("document.getElementById('studioAudioAction')?.textContent==='Retry PCM'&&!document.getElementById('studioAudioAction').disabled"),"v3 retry after capture denied/revoked")
                offers_before=ev("window.__studioHostTest.offers.length")
                starts_retry=ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")
                ev("document.getElementById('studioAudioAction').click()",True)
                denied=wait_for(lambda:ev("window.__studioHostTest.offers["+str(offers_before)+"]"),"owner denied fresh v3 retry")
                assert denied["audio"] is True and denied["requested"] is None and denied["selected"] is None and denied["audioLine"] is True
                assert ev("window.__studioHostTest.deletes.some(p=>p.sid==="+json.dumps(old_v3_id)+"&&[200,204,404].includes(p.status))"), "old possible capture was not confirmed retired"
                wait_for(lambda:ev("document.getElementById('sound')?.disabled===false"),"denied retry falls back to ordinary audio")
                time.sleep(0.3)
                assert ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")==starts_retry
                stream_panel()
                assert ev("document.getElementById('studioAudioProfile').value")== "44100-16-long"
                assert ev("document.getElementById('studioAudioStatus').textContent.includes('Requested: PCM') && document.getElementById('studioAudioStatus').textContent.includes('Actual:')")
                rc,_=post("/api/studio/pcm",{"enabled":True});assert rc==200
                resumes_before=ev("window.__studioHostTest.resumes.length")
                offers_before=ev("window.__studioHostTest.offers.length")
                wait_for(lambda:ev("document.getElementById('studioAudioAction')?.textContent==='Retry PCM'&&!document.getElementById('studioAudioAction').disabled"),"one retry available after local reauthorization")
                ev("(()=>{const b=document.getElementById('studioAudioAction');b.click();b.click();})()",True)
                second=wait_for(lambda:ev("window.__studioHostTest.offers["+str(offers_before)+"]"),"one-click v3 retry selects exact authorized profile")
                assert second["requested"]==LONG and second["selected"]==LONG and second["sid"]!=denied["sid"]
                valid_offer=ev("window.__studioHostTest.lastFixtureOffer")
                retry=wait_for(lambda:ev("window.__studioHostTest.starts.filter(s=>s.start===true)["+str(starts_retry)+"]"),"one-click v3 native capture attempt",20)
                assert retry["sid"]==second["sid"] and retry["status"] in (200,409)
                assert ev("window.__studioHostTest.readyProbes.some(p=>p.sid==="+json.dumps(second["sid"])+"&&p.txReady&&!p.revoked)")
                assert ev("window.__studioHostTest.resumes.length")==resumes_before+1
                assert ev("window.__studioHostTest.resumes.at(-1).activation===true")
                assert ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")==starts_retry+1
                if retry["status"]==409:
                    h=get("/api/sessions/"+second["sid"]+"/stats").get("studioPCM") or {}
                    assert h.get("state")=="capture-init-failed" and not h.get("captureRunning")
                print("One-click v3 Retry: owner deny no capture/requested preference retained, re-enable exact new offer+one gesture/start, no second click")
                # Actual live change if the runner has a physical/virtual render
                # endpoint. The standard hosted runner legitimately refuses
                # capture; local message + Offline actual worklet are tested
                # independently even without that endpoint.
                if retry["status"]==200:
                    stream_panel()
                    counts_before=ev("(()=>{const x=window.__studioHostTest;return [x.offers.length,x.starts.length,x.channels.length,x.audioRenegotiations];})()")
                    ev("""(()=>{const e=document.getElementById('studioConcealment');e.value='strict';
                                 e.dispatchEvent(new Event('change',{bubbles:true}));})()""",True)
                    wait_for(lambda:ev("window.__studioHostTest.gapModeAcks.at(-1)==='strict'"),"active packaged worklet applies strict")
                    assert ev("(()=>{const x=window.__studioHostTest;return [x.offers.length,x.starts.length,x.channels.length,x.audioRenegotiations];})()")==counts_before
                    h=get("/api/sessions/"+second["sid"]+"/stats").get("studioPCM") or {}
                    assert h.get("captureRunning") is True and not h.get("revoked")
                    print("Active native PCM session retained while worklet switches local gap mode")
                ev("if(document.getElementById('panel').open)document.getElementById('panel').close()")
                wait_for(lambda:ev("document.getElementById('sound').getAttribute('aria-pressed')==='true'"),"audio enabled before v3 hard mute")
                ev("document.getElementById('sound').click()",True)
                wait_for(lambda:ev(hard_muted),"long-packet Sound OFF hard-mutes both lanes")
                time.sleep(0.5)
                assert ev(hard_muted), "late long-packet callback undid mute"
                print("Packaged viewer + actual Windows host: explicit TRP3 offer/DCEP, correct time-scaled buffer, consent, Opus retained, hard mute: PASS")
                # Exercise malformed profile fields through the actual native
                # Windows offer route using the fixture's real browser SDP.
                # Each separate synthetic session is immediately retired; no
                # microphone/device access, raw SDP or credentials in logs.
                assert valid_offer["audio"] is True and valid_offer["studioPCM"]==LONG
                invalid_profiles=[
                    {"version":3,"rate":44100,"bits":16,"frames":120},
                    {"version":3,"rate":44100,"bits":16},
                    {"version":3,"rate":44100,"bits":16,"frames":"240"},
                    {"version":3,"rate":48000,"bits":24,"frames":240},
                ]
                for invalid in invalid_profiles:
                    # An empty synthetic client identity opts out of the
                    # host's displacement policy; keep the real viewer.
                    rc,result=post("/api/offer",{**valid_offer,"clientId":"","studioPCM":invalid})
                    assert rc==200 and isinstance(result.get("sessionID"),str), "malformed PCM must preserve valid ordinary audio offer"
                    invalid_sid=result["sessionID"]
                    try:
                        assert "studioPCM" not in result and "\nm=audio " in result["sdp"], "invalid long profile was accepted or legacy audio removed"
                        assert not get("/api/sessions/"+invalid_sid+"/stats").get("studioPCM")
                        code,_=post("/api/sessions/"+invalid_sid+"/studio",{"start":True})
                        assert code==409, "malformed offer authorized capture"
                    finally:
                        req=urllib.request.Request(url+"/api/sessions/"+invalid_sid,method="DELETE",
                            headers={"X-TailRemote-Local":key,"Origin":url})
                        with urllib.request.urlopen(req,timeout=10) as res: assert res.status in (200,204)
                print("Native malformed TRP3 frames/type/missing-profile route: exact reject with legacy Opus retained; no capture")
                # Existing active viewer session must not be retired by an
                # invalid or unconfirmed endpoint selection. The only remote
                # diagnostics added are fixed booleans, not device IDs/names.
                current_id=ev("window.__studioHostTest.offers.at(-1).sid")
                current_diag=get("/api/sessions/"+current_id+"/stats")
                assert isinstance(current_diag.get("audioEndpointUnavailable"),bool)
                assert all(k not in current_diag for k in ("audioRenderSelection","renderEndpoints","captureEndpoints"))
                rc,_=post("/api/studio/audio-endpoints",{"renderID":"__fixture_missing_render_endpoint__","confirmDisconnect":True})
                assert rc==409
                assert isinstance(get("/api/sessions/"+current_id+"/stats"),dict)
                # A real active MMDevice may be absent on Windows Actions.
                # If present, explicit source change must retire the old
                # native session; no Win audio defaults or physical capture
                # are modified by this test. Mock UIA tests select regardless.
                endpoints=get("/api/studio/audio-endpoints")
                if endpoints["renderEndpoints"]:
                    chosen=endpoints["renderEndpoints"][0]["id"]
                    rc,_=post("/api/studio/audio-endpoints",{"renderID":chosen,"confirmDisconnect":False})
                    assert rc==409 and isinstance(get("/api/sessions/"+current_id+"/stats"),dict)
                    starts=ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")
                    rc,picked=post("/api/studio/audio-endpoints",{"renderID":chosen,"confirmDisconnect":True})
                    assert rc==200 and picked["selected"]["id"]==chosen and picked["retiredSessions"]>=1
                    rc,_=post("/api/sessions/"+current_id+"/studio",{"start":True})
                    assert rc==404, "retired endpoint epoch accepted old capture start"
                    try:
                        get("/api/sessions/"+current_id+"/stats")
                        raise AssertionError("old endpoint session survived")
                    except urllib.error.HTTPError as error:
                        assert error.code==404
                    assert ev("window.__studioHostTest.starts.filter(s=>s.start===true).length")==starts
                    rc,reset=post("/api/studio/audio-endpoints",{"renderID":"","confirmDisconnect":True})
                    assert rc==200 and reset["selected"]["id"]==""
                    print("Actual native endpoint selection revoked active viewer; old capture denied, default restored without Windows setting change")
                else:
                    print("No active Windows render endpoint on fixture; actual named source retirement remains physical testing (invalid selection kept live session)")


            except Exception:
                # Deliberately omit keys, addresses, SDP and session identifiers.
                if cdp:
                    try:
                        summary=ev("""(() => {
                          const x=window.__studioHostTest;if(!x)return {};
                          return {offers:x.offers.map(({sid,...v})=>v),starts:x.starts.map(({sid,...v})=>v),resumes:x.resumes,
                            audioRenegotiations:x.audioRenegotiations,buffers:x.buffers,
                            channels:x.channels.map(c=>({label:c.label,state:c.channel.readyState,peer:c.pc.connectionState}))};
                        })()""")
                        print("Sanitized signaling probe:",summary)
                        last=ev("window.__studioHostTest?.offers?.at(-1)?.sid")
                        if last: print("Sanitized native PCM diagnostics:",get("/api/sessions/"+last+"/stats").get("studioPCM"))
                    except Exception: pass
                raise
            finally:
                if cdp:
                    try:
                        cdp.call("Browser.close",timeout=3.0)
                    except Exception:
                        pass
                    cdp.close()
                if browser and browser.poll() is None:
                    try: browser.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        browser.terminate()
                        try: browser.wait(timeout=3)
                        except subprocess.TimeoutExpired: browser.kill();browser.wait()
                if proxy:
                    proxy.shutdown();proxy.server_close()
                if host.poll() is None:
                    try: host.stdin.write("stop\n");host.stdin.flush()
                    except OSError: pass
                    try: host.wait(timeout=10)
                    except subprocess.TimeoutExpired: host.kill();host.wait()
                if host.stdin: host.stdin.close()
                if host.stdout: host.stdout.close()
    return 0


if __name__=="__main__":
    raise SystemExit(main())
