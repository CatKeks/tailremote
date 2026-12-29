#!/usr/bin/env python3
"""Real Windows Host.cpp HTTP fixture + bundled production Chrome viewer.

Tests the user's audio=false -> Sound enabled -> new PCM offer case. Uses a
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
PROBE = r"""
(() => {
  const x = window.__studioHostTest = {offers:[], starts:[], audioRenegotiations:0, channels:[]};
  const realFetch=window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const path=new URL(typeof input==='string'?input:input.url,location.href).pathname;
    const method=init?.method || (typeof input!=='string'&&input.method) || 'GET';
    const result=await realFetch(input, init);
    if(method==='POST' && path==='/api/offer') {
      const offer=JSON.parse(init.body);
      const ack=await result.clone().json();
      x.offers.push({audio:offer.audio,requested:offer.studioPCM??null,selected:ack.studioPCM??null,
                     sid:ack.sessionID,status:result.status,audioLine:typeof ack.sdp==='string'&&ack.sdp.includes('\nm=audio ')});
    } else if (method==='POST' && path.endsWith('/studio')) {
      const body=JSON.parse(init.body);
      const response=await result.clone().json();
      x.starts.push({start:body.start,status:result.status,active:response.active??null});
    } else if (method==='POST' && path.endsWith('/audio')) {
      x.audioRenegotiations++;
    }
    return result;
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
        env["TAILREMOTE_STUDIO_PCM_OUT"] = "1"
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
                status=get("/api/status")
                assert status.get("studioPCMVersion")==2, "Fixture host PCM opt-in absent"
                display_ids=[d["id"] for d in status.get("displays",[]) if isinstance(d.get("id"),str)]
                assert display_ids, "Windows CI has no enumerated display; actual signaling test could not run"
                print("Windows fixture: host PCM opt-in visible; local display available")
                profile=root / "chrome"; profile.mkdir()
                browser,ws=launch_chrome(chrome,profile)
                cdp=CDPClient(ws,timeout=35.0,handshake_timeout=15.0)
                _,sid=open_cdp_target(cdp)
                proxy=LocalFixtureProxy(url,key)
                threading.Thread(target=proxy.serve_forever,daemon=True).start()
                viewer_url=f"http://127.0.0.1:{proxy.server_port}"
                init=PROBE + "\nfor (const id of "+json.dumps(display_ids)+") localStorage.setItem('tailremote.display.'+id, JSON.stringify({audio:false,dataSaver:true}));"
                cdp.call("Page.addScriptToEvaluateOnNewDocument",{"source":init},session_id=sid)
                cdp.call("Page.navigate",{"url":viewer_url+"/?studioPCM=48000-24&codec=h264"},session_id=sid)
                def ev(js,gesture=False):
                    return cdp.evaluate(js,sid,user_gesture=gesture,timeout=30)
                first=wait_for(lambda:ev("window.__studioHostTest?.offers?.[0]"),"muted initial offer")
                assert first["status"]==200 and first["audio"] is False
                assert first["requested"] is None and first["selected"] is None
                assert first["audioLine"] is False
                wait_for(lambda:ev("document.getElementById('sound')?.disabled===false && window.__studioHostTest.channels.some(c=>c.label==='input'&&c.channel.readyState==='open')"),"first connection ready")
                assert not get("/api/sessions/"+first["sid"]+"/stats").get("studioPCM")
                print("Muted initial offer: audio=false, no PCM request/ack, no selected host lane")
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
                assert second["sid"]!=first["sid"], "expected distinct replacement session"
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
                assert ev("window.__studioHostTest.starts.length")==0
                print("Actual Windows TX-only lane ready via ICE/DTLS/DCEP, no capture or packets before gesture")
                # Inspect real Stream panel, not mocks. No audio activation on opening diagnostics.
                ev("document.getElementById('qualityButton').click(); document.querySelector('#panel details').open=true;")
                line=wait_for(lambda:ev("Array.from(document.querySelectorAll('#panel dt')).find(e=>e.textContent==='Studio PCM')?.nextElementSibling?.textContent?.includes('waiting-gesture')"),"Stream/Advanced waiting-gesture diagnostic")
                assert ev("window.__studioHostTest.starts.length")==0
                # Explicit Start PCM control in the actual Stream panel uses
                # the same gesture/start path as a click on the picture. No
                # auto-start/mic/browser permission or unrelated input.
                wait_for(lambda:ev("Array.from(document.querySelectorAll('#panel button')).some(b=>b.textContent==='Start PCM'&&!b.disabled&&!b.parentElement.hidden)"),"explicit Start PCM control")
                ev("Array.from(document.querySelectorAll('#panel button')).find(b=>b.textContent==='Start PCM').click()",True)
                start=wait_for(lambda:ev("window.__studioHostTest.starts.find(s=>s.start===true)"),"explicit authenticated Studio start",15)
                assert start["status"] in (200,409), "unexpected start response"
                if start["status"]==200:
                    assert start["active"] is True
                    print("Explicit /studio start accepted; CI may have no physical or active audio source")
                else:
                    # No audio hardware is required for signaling. A particular
                    # WASAPI initialization refusal is acceptable on a runner.
                    assert start["active"] is None
                    h=get("/api/sessions/"+second["sid"]+"/stats").get("studioPCM") or {}
                    assert h.get("state")=="capture-init-failed", f"Unexpected host start state: {h.get('state')}"
                    assert h.get("captureRunning") is False
                    print("Explicit /studio correctly rejected by unavailable WASAPI capture; physical output remains untested")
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
                print("Windows production signaling + TX-only transport + diagnostic + consent regression: PASS")
            except Exception:
                # Deliberately omit keys, addresses, SDP and session identifiers.
                if cdp:
                    try:
                        summary=ev("""(() => {
                          const x=window.__studioHostTest;if(!x)return {};
                          return {offers:x.offers.map(({sid,...v})=>v),starts:x.starts,
                            audioRenegotiations:x.audioRenegotiations,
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
