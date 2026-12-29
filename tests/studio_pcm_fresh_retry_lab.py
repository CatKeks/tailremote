"""Isolated A/B lab: compare no-retry baseline with bounded fresh admission.

Both native binaries use the same release of the complete TailRTC transport,
same synthetic media, actual Chromium, same deterministic proxy scenarios.
Only the explicitly selected compile-time lab policy differs. No user data.
The report is descriptive, not a production acceptance gate.
"""
from __future__ import annotations

import argparse
import json
import statistics
import tempfile
import threading
import time
from pathlib import Path

import studio_pcm_flight_video_benchmark as base


class LabProxy(base.Proxy):
    def __init__(self,*args,config,**kwargs):
        self.config=config
        self.armed=None
        self.burst_drops=0
        self.microburst_drops=0
        self.outage_drops=0
        super().__init__(*args,**kwargs)
        self.rng.seed(config.get("seed",137))

    def arm(self):
        if self.armed is not None:
            raise RuntimeError("proxy already armed")
        self.armed=time.monotonic()

    def queue(self,s,data,dst):
        if self.armed is not None:
            elapsed=time.monotonic()-self.armed
            # 500 ms interruption of arrivals into the bidirectional UDP
            # proxy. Datagrams already in its delay queue may still emerge.
            if self.config.get("outage") and 3.2<=elapsed<3.7:
                self.outage_drops+=1
                return
            # Mild downstream-only shock: 2 short 10ms encrypted-app
            # interruptions on the otherwise usable 50–100ms RTT path.
            if (self.config.get("microburst") and s is self.front and data and data[0]==23 and
                any(lo<=elapsed<hi for lo,hi in ((1.5,1.51),(4.5,4.51)))):
                self.microburst_drops+=1
                return
            # Three reproducible short application-record burst losses.
            # Do not infer the contents of encrypted DTLS records.
            if (self.config.get("burst") and data and data[0]==23 and
                any(lo<=elapsed<hi for lo,hi in ((1.5,1.54),(3.1,3.16),(5.3,5.345)))):
                self.burst_drops+=1
                return
        super().queue(s,data,dst)

    def close(self):
        out=super().close()
        out.update(burstDrops=self.burst_drops,outageDrops=self.outage_drops,microburstDrops=self.microburst_drops)
        return out


class LabHandler(base.Handler):
    def do_GET(self):
        if self.path=="/web/studio-pcm-playout-worklet.js":
            self.reply((base.ROOT/self.path.lstrip("/")).read_bytes(),"text/javascript")
        else:
            super().do_GET()

    def do_POST(self):
        if self.path=="/arm":
            if self.server.proxy is None:
                self.send_error(409)
                return
            self.server.proxy.arm()
            self.reply(b"OK","text/plain")
        else:
            super().do_POST()


# Keep actual original SDP/transport and encoded/video fixture path. Add
# only the loss clock handshake and sequence-gap summary.
base.Handler=LabHandler
JS=base.JS.replace(
    "timer=setInterval(()=>{if(input.readyState==='open')",
    "if(!(await fetch('/arm',{method:'POST'})).ok)throw Error('arm failed');\n    timer=setInterval(()=>{if(input.readyState==='open')"
).replace(
    "return {received:seen.size,receivedFrames:",
    """let longestMissing=0,missing=0;
    for(let i=0;i<Math.floor(rate*8/frames);i++){
      missing=seen.has(i)?0:missing+1;longestMissing=Math.max(longestMissing,missing);
    }
    // Offline render of actual arrival trace through the unchanged production
    // jitter/re-anchor algorithm at fixed 128-frame quantum. Synthetic samples
    // recreated by sequence, no additional recording. Stop at last arrival
    // (not end-of-stream silence), no actual AudioContext/device claim.
    const {StudioPCMPlayout}=await import('/web/studio-pcm-playout-worklet.js');
    const format={version,rate,bits,frames},scale=120/frames;
    const replay=new StudioPCMPlayout({format,renderRate:rate,authorized:true,
      target:Math.ceil(40*scale),maxTarget:Math.ceil(56*scale),
      capacity:2**Math.ceil(Math.log2(128*scale)),adaptiveStep:Math.ceil(4*scale)});
    const sequences=[...seen],left=new Float32Array(128),right=new Float32Array(128);
    let rendered=0;
    for(let i=0;i<times.length;i++){
      const target=Math.round((times[i]-times[0])*rate/1000);
      while(rendered+128<=target){replay.render(left,right);rendered+=128;}
      const sequence=sequences[i],samples=new Int32Array(frames*2);
      for(let j=0;j<samples.length;j++)samples[j]=((sequence*frames*2+j)*31)%10000-5000;
      replay.push({format,sequence,frameStart:BigInt(sequence)*BigInt(frames),samples});
    }
    const p=replay.snapshotStats();
    const playoutReplay={accepted:p.accepted,gaps:p.gaps,late:p.lateDrops,far:p.farDrops,invalid:p.invalidDrops,
       reanchors:p.reanchors,underruns:p.underruns,skipped:p.skippedPackets,
       playedFrames:p.playedPacketFrames,bufferedAfterStart:p.postStartSilenceFrames,renderClockFrames:p.renderClockFrames,
       queueHighWater:p.highWater,maxArrivalGapFrames:p.maxArrivalGapFrames};
    return {playoutReplay,longestMissingRun:longestMissing,received:seen.size,receivedFrames:"""
)
assert "/arm" in JS and "longestMissingRun" in JS


class LabServer(base.Server):
    # The existing host finish() reads and discards stderr except the
    # native+media metrics. Capture the additional compile-time lab fields.
    def finish(self):
        import re
        p=self.proc;self.proc=None
        if p is None:raise RuntimeError("missing native fixture")
        try:
            out,err=p.communicate(timeout=20)
            lines=err.decode(errors="replace").splitlines()
            if p.returncode!=0 or out.strip()!=b"PASS":
                raise RuntimeError(f"Native fixture failed ({p.returncode}): "+"\n".join(lines[-20:]))
            result=[]
            for prefix in ("load_metrics ","load_media ","retry_metrics ","age_metrics "):
                line=next((x for x in lines if x.startswith(prefix)),None)
                if line is None:raise RuntimeError("missing "+prefix)
                result.append({k:int(v) for k,v in re.findall(r"(\w+)=(\d+)",line)})
            return result
        finally:
            if p.poll() is None:p.kill();p.communicate()


def summarize(rows):
    by={}
    for row in rows:
        key=(row["scenario"]["name"],row["variant"])
        by.setdefault(key,[]).append(row)
    result=[]
    for name in sorted({k[0] for k in by}):
        variants={}
        for variant in ("baseline","candidate"):
            subset=by[name,variant]
            def median(path):return statistics.median(path(x) for x in subset)
            variants[variant]={
                "receivedPercent":round(median(lambda x:100*x["browser"]["received"]/x["native"]["generated"]),3),
                "cwndDrops":median(lambda x:x["native"]["cwnd_drop"]),
                "flightDrops":median(lambda x:x["native"]["flight_drop"]),
                "queueFullDrops":median(lambda x:x["native"]["full_drop"]),
                "queueStaleDrops":median(lambda x:x["native"]["stale_drop"]),
                "totalBeforeWireDrops":median(lambda x:sum(x["native"][k] for k in ("full_drop","stale_drop","transport_drop","revoked_drop"))),
                "queueHighWater":max(x["age"]["queue_high_water"] for x in subset),
                "preAgeMaxUs":max(x["age"]["pre_age_max_us"] for x in subset),
                "handoffAgeMaxUs":max(x["age"]["handoff_age_max_us"] for x in subset),
                "handoffAgeP95UpperUs":median(lambda x:x["age"]["handoff_age_p95_upper_us"]),
                "retryRecovered":median(lambda x:x["retry"]["recovered"]),
                "retryDeferrals":median(lambda x:x["retry"]["deferrals"]),
                "retryGrowthDrops":median(lambda x:x["retry"]["growth_drops"]),
                "replayGaps":median(lambda x:x["browser"]["playoutReplay"]["gaps"]),
                "replayLateDrops":median(lambda x:x["browser"]["playoutReplay"]["late"]),
                "replayReanchors":median(lambda x:x["browser"]["playoutReplay"]["reanchors"]),
                "replayUnderruns":median(lambda x:x["browser"]["playoutReplay"]["underruns"]),
                "replayPlayedFrames":median(lambda x:x["browser"]["playoutReplay"]["playedFrames"]),
                "replayBufferedAfterStart":median(lambda x:x["browser"]["playoutReplay"]["bufferedAfterStart"]),
                "retryMaxAgeUs":max(x["retry"]["max_age_us"] for x in subset),
                "maxGapMs":median(lambda x:x["browser"]["maxGapMs"]),
                "longestMissingRun":median(lambda x:x["browser"]["longestMissingRun"]),
                "controlRttP95":median(lambda x:x["browser"]["controlRttP95"]),
                "controlRttMax":median(lambda x:x["browser"]["controlRttMax"]),
                "videoFramesDecoded":median(lambda x:x["browser"]["framesDecoded"]),
                "videoBytes":median(lambda x:x["browser"]["videoBytes"]),
                "opusPackets":median(lambda x:x["browser"]["opusPackets"]),
                "allControlProbesAcked":all(x["browser"]["probes"]==x["browser"]["probeAcks"] for x in subset)
            }
        result.append({"name":name,**variants})
    return result


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--baseline",type=Path,required=True)
    parser.add_argument("--candidate",type=Path,required=True)
    parser.add_argument("--chrome")
    parser.add_argument("--bits",type=int,choices=(16,24),default=16)
    parser.add_argument("--rounds",type=int,choices=(1,2),default=2)
    parser.add_argument("--report",type=Path,required=True)
    args=parser.parse_args()
    hosts={key:getattr(args,key).resolve(strict=True) for key in ("baseline","candidate")}
    rate,bits=(44100,16) if args.bits==16 else (48000,24)
    cases=[
        dict(name="stable-50ms",low=23,high=29,ordered=True,rateCap=0),
        dict(name="mild-ordered-70-90ms",low=35,high=45,ordered=True,rateCap=4200,microburst=True),
        dict(name="mild-ordered-50-100ms",low=25,high=50,ordered=True,rateCap=4200,microburst=True),
        dict(name="mild-reordered-80-100ms",low=40,high=50,ordered=False,rateCap=4200,microburst=True),
        dict(name="jitter-50-150ms",low=25,high=75,ordered=False,rateCap=4200),
        dict(name="recurrent-short-loss",low=25,high=75,ordered=False,rateCap=4200,burst=True),
        dict(name="500ms-outage",low=25,high=75,ordered=False,rateCap=4200,outage=True),
        dict(name="2600kbps-shared-bottleneck",low=30,high=55,ordered=True,rateCap=2600),
    ]
    rows=[]
    with tempfile.TemporaryDirectory(prefix="pcm-retry-lab-") as root:
        media=base.make_media(Path(root))
        server=LabServer(hosts["baseline"],media)
        thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
        try:
            with tempfile.TemporaryDirectory(prefix="pcm-retry-browser-",ignore_cleanup_errors=True) as td:
                proc,ws=base.launch_chrome(base.find_chrome(args.chrome),Path(td))
                cdp=None
                try:
                    cdp=base.CDPClient(ws,timeout=60,handshake_timeout=15)
                    target=cdp.call("Target.createTarget",{"url":"about:blank"})["targetId"]
                    sid=cdp.call("Target.attachToTarget",{"targetId":target,"flatten":True})["sessionId"]
                    cdp.call("Page.enable",session_id=sid);cdp.call("Runtime.enable",session_id=sid)
                    cdp.call("Page.navigate",{"url":f"http://127.0.0.1:{server.server_port}/"},session_id=sid)
                    until=time.monotonic()+10
                    while time.monotonic()<until:
                        if cdp.evaluate("document.title==='PCM WAN benchmark'",sid):break
                        time.sleep(.05)
                    else:raise RuntimeError("fixture page not ready")
                    for round_no in range(args.rounds):
                        for index,case in enumerate(cases):
                            # Alternate A/B order to reduce systematic warm-up effects.
                            order=("candidate","baseline") if (round_no+index)%2 else ("baseline","candidate")
                            config=dict(rate=rate,bits=bits,version=3,frames=240 if bits==16 else 160,
                                        media=True,loss=0,spikes=False,seed=137+round_no,**case)
                            for variant in order:
                                server.host=hosts[variant]
                                base.Proxy=lambda *a,**kw:LabProxy(*a,config=config,**kw)
                                browser=cdp.evaluate(f"({JS})({json.dumps(config)})",sid,timeout=60)
                                native,host_media,retry,age=server.finish()
                                proxy=server.close_proxy()
                                row=dict(scenario=config,round=round_no,variant=variant,native=native,media=host_media,
                                         retry=retry,age=age,browser=browser,proxy=proxy)
                                print("Fresh retry A/B:",json.dumps(row),flush=True)
                                rows.append(row)
                                args.report.write_text(json.dumps({"rows":rows},indent=2))
                                # Safety invariants only. Performance can be worse: that is a result.
                                assert retry["variant"]==(variant=="candidate")
                                assert retry["max_age_us"]<=20000 and retry["recovered"]<=retry["deferrals"]
                                assert retry["expired"]<=retry["deferrals"]
                                assert retry["attempts"]<=retry["deferrals"] and retry["growth_drops"]<=retry["deferrals"]
                                assert browser["playoutReplay"]["invalid"]==0
                                assert age["queue_high_water"]<=8 and age["handoff_age_p95_upper_us"]<=age["handoff_age_max_us"]
                                assert age["pre_age_max_us"]<=20000
                                assert native["generated"]*config["frames"]==rate*8
                                assert native["admitted"]==native["handed"]+native["transport_drop"]+native["stale_drop"]+native["revoked_drop"]
                                assert 0<browser["received"]<=native["handed"]<=native["generated"]
                                assert browser["probes"]==native["probes"]==host_media["probe_acks"]==browser["probeAcks"]
                                assert browser["videoBytes"]>0 and browser["framesDecoded"]>0 and browser["opusBytes"]>0
                                if case.get("burst"):assert proxy["burstDrops"]>0
                                # A 10ms window may catch zero application packets; report rather than manufacture a drop.
                                if case.get("outage"):assert proxy["outageDrops"]>0
                    summary=summarize(rows)
                    args.report.write_text(json.dumps({"rows":rows,"summary":summary},indent=2))
                    print("Fresh retry A/B summary:",json.dumps(summary),flush=True)
                finally:
                    if cdp:
                        try:cdp.call("Browser.close",timeout=3)
                        except (TimeoutError,RuntimeError):pass
                        cdp.close()
                    try:proc.wait(timeout=5)
                    except base.subprocess.TimeoutExpired:proc.kill();proc.wait()
        finally:
            server.abort();server.shutdown();server.server_close();thread.join(3)


if __name__=="__main__":main()
