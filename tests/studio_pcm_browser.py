#!/usr/bin/env python3
"""Synthetic Chromium-to-native Studio PCM receive gate. No media permission.

Serves only test modules over ephemeral loopback HTTP. For each profile the
native test executable answers SDP; actual Chrome uses ICE + DTLS + SCTP.
This does NOT exercise the production viewer, physical audio or native TX.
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
from urllib.parse import parse_qs, urlparse

from e2e.smoke.cdp import CDPClient
from e2e.smoke.web_harness import find_chrome, launch_chrome

ROOT = Path(__file__).resolve().parent.parent
PROFILES = {(44100, 16), (44100, 24), (48000, 16), (48000, 24)}


class FixtureServer(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self, native_host: Path):
        super().__init__(("127.0.0.1", 0), FixtureHandler)
        self.native_host = native_host
        self.fixture: subprocess.Popen[bytes] | None = None

    def finish_fixture(self) -> None:
        if self.fixture is None:
            raise RuntimeError("Browser did not produce an SDP offer")
        p = self.fixture
        self.fixture = None
        try:
            out, err = p.communicate(timeout=20)
            if p.returncode != 0 or out.strip() != b"PASS":
                raise RuntimeError(f"Native fixture failed ({p.returncode}): {out!r}\n{err.decode(errors='replace')}")
            print(err.decode(errors="replace").strip())
        finally:
            if p.poll() is None:
                p.kill()
                p.communicate()

    def abort_fixture(self) -> None:
        if self.fixture:
            self.fixture.kill()
            out, err = self.fixture.communicate()
            print(f"Native fixture aborted: {out!r}\n{err.decode(errors='replace')}")
            self.fixture = None


class FixtureHandler(http.server.BaseHTTPRequestHandler):
    server: FixtureServer

    def log_message(self, *args):
        pass

    def reply(self, content: bytes, kind: str, status: int = 200):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(content)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(content)

    def do_GET(self):
        if self.path == "/":
            self.reply(b"<!doctype html><title>Studio PCM synthetic fixture</title>", "text/html")
        elif self.path == "/favicon.ico":
            self.reply(b"", "image/x-icon")
        elif self.path in {"/web/pcm-audio-wire.js", "/web/studio-pcm-channel.js"}:
            self.reply((ROOT / self.path.lstrip("/")).read_bytes(), "text/javascript")
        else:
            self.send_error(404)

    def do_POST(self):
        uri = urlparse(self.path)
        query = parse_qs(uri.query)
        try:
            if uri.path != "/offer" or self.server.fixture is not None:
                raise ValueError("wrong path or active fixture")
            rate, bits = int(query["rate"][0]), int(query["bits"][0])
            enabled = query["enabled"][0]
            if (rate, bits) not in PROFILES or enabled not in {"0", "1"}:
                raise ValueError("invalid fixture profile")
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size < 65535:
                raise ValueError("invalid SDP length")
            offer = self.rfile.read(size)
            if len(offer) != size:
                raise ValueError("truncated SDP")
            proc = subprocess.Popen(
                [str(self.server.native_host), str(rate), str(bits), enabled],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )
            self.server.fixture = proc
            assert proc.stdin and proc.stdout
            proc.stdin.write(offer)
            proc.stdin.close()
            proc.stdin = None
            n = int(proc.stdout.readline(32))
            if not 0 < n < 65535:
                raise ValueError("invalid SDP answer length")
            answer = proc.stdout.read(n)
            if len(answer) != n:
                raise ValueError("truncated SDP answer")
            self.reply(answer, "application/sdp")
        except (ValueError, KeyError, OSError) as e:
            self.reply(str(e).encode(), "text/plain", 400)


JS = r"""
(async ({rate, bits, enabled}) => {
  const {openStudioPCMChannel} = await import('/web/studio-pcm-channel.js');
  const {PCM_VERSION, PCM_SAMPLES, encodePCM} = await import('/web/pcm-audio-wire.js');
  const sleep = ms => new Promise(r => setTimeout(r, ms));
  async function wait(test, label, timeout = 6000) {
    const until = performance.now() + timeout;
    while (performance.now() < until) {
      if (test()) return;
      await sleep(20);
    }
    throw new Error('Timed out: ' + label);
  }
  function check(condition, reason) {
    if (!condition) throw new Error(reason);
  }
  const pc = new RTCPeerConnection({iceServers: []});
  let adapter;
  try {
    pc.addTransceiver('video', {direction: 'recvonly'});
    const input = pc.createDataChannel('input', {ordered: true});
    const messages = [];
    input.addEventListener('message', e => messages.push(e.data));
    const profile = {rate, bits};
    const caps = {pcmVersion: PCM_VERSION, enabled: true, formats: [profile]};
    adapter = openStudioPCMChannel(pc, {
      local: caps, remote: caps, preferred: profile, authorized: true
    });
    check(adapter !== null, 'test negotiation rejected');
    // Deliberately make a second (unauthorized) Studio OPEN. The native sink
    // may accept exactly one, so open this only after the primary is open.
    await pc.setLocalDescription(await pc.createOffer());
    await wait(() => pc.iceGatheringState === 'complete', 'ICE gather');
    const res = await fetch('/offer?rate=' + rate + '&bits=' + bits +
                            '&enabled=' + Number(enabled),
                            {method:'POST', body:pc.localDescription.sdp});
    const answer = await res.text();
    check(res.ok, 'SDP answer failed: ' + answer);
    await pc.setRemoteDescription({type:'answer', sdp:answer});
    await wait(() => input.readyState === 'open', 'legacy input open');
    input.send('control-ping');
    await wait(() => messages.includes('control-pong'), 'legacy native reply');

    function packet(idx, format = profile) {
      const limit = format.bits === 16 ? 32768 : 8388608;
      const samples = Int32Array.from({length: PCM_SAMPLES}, (_, i) =>
        i === 0 ? -limit : i === 1 ? limit - 1 : ((i * 37 + idx * 11) % 1000) - 500);
      return {format, sequence:17 + idx,
              frameStart:0x123456789abcdef0n + BigInt(idx * 120), samples};
    }
    // A valid PCM frame on legacy input must not become keyboard/user data.
    input.send(encodePCM(packet(0)));
    if (enabled) {
      await wait(() => adapter.channel.readyState === 'open', 'dedicated PCM open');
      adapter.channel.send('not input');
      adapter.channel.send(encodePCM(packet(0)).slice(0, -1));
      adapter.channel.send(encodePCM(packet(0, {rate:rate === 44100 ? 48000 : 44100, bits})));
      const extra = pc.createDataChannel('studio-pcm-v2', {ordered:false, maxRetransmits:0});
      for (const idx of [2, 0, 1]) {
        check(adapter.send(packet(idx)), 'synthetic send unexpectedly blocked');
        await sleep(40);
      }
      await sleep(250);
      check(extra.readyState !== 'open', 'extra PCM stream accepted');
    } else {
      await sleep(350);
      check(adapter.channel.readyState !== 'open', 'disabled native gate accepted OPEN');
      check(!adapter.send(packet(0)), 'disabled channel sent PCM');
    }
    input.send('control-done');
    await wait(() => messages.includes('done-ack'), 'legacy final native reply');
    check(messages.length === 2, 'unexpected legacy messages: ' + messages);
    return {rate, bits, enabled, messages, state:pc.connectionState};
  } finally {
    if (adapter) adapter.close();
    pc.close();
  }
})
"""


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", required=True, type=Path)
    parser.add_argument("--chrome")
    args = parser.parse_args()
    chrome_path = find_chrome(args.chrome)
    native = args.host.resolve(strict=True)
    scenarios = [(rate, bits, True) for rate, bits in sorted(PROFILES)] + [(48000, 24, False)]
    server = FixtureServer(native)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        with tempfile.TemporaryDirectory(prefix="tailremote-studio-browser-") as td:
            proc, ws_url = launch_chrome(chrome_path, Path(td))
            cdp = None
            try:
                cdp = CDPClient(ws_url, timeout=35.0, handshake_timeout=15.0)
                target_id = cdp.call("Target.createTarget", {"url":"about:blank"})["targetId"]
                sid = cdp.call("Target.attachToTarget", {"targetId":target_id, "flatten":True})["sessionId"]
                cdp.call("Page.enable", session_id=sid)
                cdp.call("Runtime.enable", session_id=sid)
                cdp.call("Page.navigate", {"url":f"http://127.0.0.1:{server.server_port}/"}, session_id=sid)
                deadline = time.monotonic() + 10
                while time.monotonic() < deadline:
                    try:
                        if cdp.evaluate("document.title === 'Studio PCM synthetic fixture'", sid):
                            break
                    except RuntimeError:
                        pass
                    time.sleep(0.05)
                else:
                    raise RuntimeError("Fixture page failed to load")
                for rate, bits, enabled in scenarios:
                    config = json.dumps({"rate":rate, "bits":bits, "enabled":enabled})
                    result = cdp.evaluate(f"({JS})({config})", sid, timeout=35.0)
                    server.finish_fixture()
                    print("Browser native receive gate:", result)
            finally:
                if cdp:
                    cdp.close()
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
    finally:
        server.abort_fixture()
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)
    print(f"Studio browser/native synthetic receive gate: PASS ({len(scenarios)} sessions)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
