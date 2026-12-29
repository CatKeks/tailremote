#!/usr/bin/env python3
"""Synthetic Chromium/native Studio PCM duplex transport. No media permission.

Serves only test modules over ephemeral loopback HTTP. For each profile the
native test executable answers SDP; actual Chrome uses ICE + DTLS + SCTP.
This exercises test-only native TX echo; no production viewer or physical audio.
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
    const echoed = [];
    const caps = {pcmVersion: PCM_VERSION, enabled: true, formats: [profile]};
    adapter = openStudioPCMChannel(pc, {
      local: caps, remote: caps, preferred: profile, authorized: true,
      onPacket: p => echoed.push(p)
    });
    check(adapter !== null, 'test negotiation rejected');
    // Chromium can report readyState=open optimistically, before DCEP ACK.
    // Only a native callback acknowledgement proves the primary gate accepted data.
    await pc.setLocalDescription(await pc.createOffer());
    await wait(() => pc.iceGatheringState === 'complete', 'ICE gather');
    const res = await fetch('/offer?rate=' + rate + '&bits=' + bits +
                            '&enabled=' + Number(enabled),
                            {method:'POST', body:pc.localDescription.sdp});
    const answer = await res.text();
    check(res.ok, 'SDP answer failed: ' + answer);
    await pc.setRemoteDescription({type:'answer', sdp:answer});
    await wait(() => input.readyState === 'open', 'legacy input open');
    let preActivationSent = 0, postRevokeSent = 0;
    if (enabled) {
      await wait(() => adapter.channel.readyState === 'open', 'dedicated local open before authorization');
      check(adapter.send(packet(101)), "pre-activation attempted send unexpectedly blocked");
      preActivationSent++;
      await sleep(150);
    }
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
    let extraSent = 0, disabledSent = 0;
    if (enabled) {
      await wait(() => adapter.channel.readyState === 'open', 'dedicated PCM local open');
      await sleep(100); // allow local DCEP exchange; state alone is not authorization
      check(adapter.send(packet(0)), 'synthetic first send unexpectedly blocked');
      await wait(() => messages.includes('studio-first-ok'), 'native callback acknowledgement');
      await wait(() => echoed.length >= 1, 'native PCM echo on dedicated channel');
      adapter.channel.send('not input');
      adapter.channel.send(encodePCM(packet(0)).slice(0, -1));
      adapter.channel.send(encodePCM(packet(0, {rate:rate === 44100 ? 48000 : 44100, bits})));
      const extra = pc.createDataChannel('studio-pcm-v2', {ordered:false, maxRetransmits:0});
      await sleep(150);
      // Send valid-format but unexpected seq from the non-authorized stream.
      // If wrongly admitted, native fixture fails with callback error.
      for (const idx of [98, 99, 100]) {
        if (extra.readyState === 'open') {
          extra.send(encodePCM(packet(idx)));
          extraSent++;
        }
        await sleep(40);
      }
      for (const idx of [2, 1]) {
        check(adapter.send(packet(idx)), 'synthetic send unexpectedly blocked');
        await sleep(40);
      }
    } else {
      // A misbehaving peer can attempt data even if native did not accept
      // its DCEP OPEN. Assert the host receives no PCM/legacy leakage, not
      // the browser's local optimistic state.
      await sleep(350);
      for (const idx of [0, 1, 2]) {
        if (adapter.send(packet(idx))) disabledSent++;
        await sleep(40);
      }
    }
    if (enabled) {
      await wait(() => echoed.length >= 3, 'all native PCM echoes');
      check(echoed.length === 3, 'unexpected native echoes');
      for (const idx of [0, 1, 2]) {
        const expected = packet(idx);
        const found = echoed.find(p => p.sequence === expected.sequence);
        check(found && found.frameStart === expected.frameStart &&
          found.format.rate === rate && found.format.bits === bits &&
          found.samples.every((v, i) => v === expected.samples[i]), 'native echo content mismatch ' + idx);
      }
    } else check(echoed.length === 0, 'disabled native TX echoed PCM');
    input.send('control-done');
    await wait(() => messages.includes('done-ack'), 'legacy final native reply');
    if (enabled) {
      check(adapter.send(packet(102)), "post-revoke attempted send unexpectedly blocked");
      postRevokeSent++;
      await sleep(150);
      check(echoed.length === 3, 'revoked RX packet echoed');
    }
    check(messages.length === (enabled ? 3 : 2), 'unexpected legacy messages: ' + messages);
    return {rate, bits, enabled, messages, extraSent, disabledSent, preActivationSent, postRevokeSent, echoes:echoed.length, state:pc.connectionState};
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
        with tempfile.TemporaryDirectory(prefix="tailremote-studio-browser-", ignore_cleanup_errors=True) as td:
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
                    print("Browser/native duplex transport:", result)
            finally:
                if cdp:
                    try:
                        cdp.call("Browser.close", timeout=3.0)
                    except (RuntimeError, TimeoutError):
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
        server.abort_fixture()
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)
    print(f"Studio browser/native synthetic duplex transport: PASS ({len(scenarios)} sessions)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
