# Test-only longer packetization A/B

Isolated from production, branch `studio-pcm-wan-longpacket`, tested source [643f90d](https://github.com/CatKeks/tailremote/commit/643f90d234c1b22b19416cd0ef99590adf6a4a93), [both CI matrix jobs green](https://github.com/CatKeks/tailremote/actions/runs/52563918121). No Windows build, no real microphone/DAW/capture, no video load, no user traffic, and no production implementation/release.

The fixture explicitly selects native TX version/rate/bits/frames in its HTTP request, validates profile and echoes it as an HTTP header and reliable native acknowledgement. V2 uses 120 frames and TRP2, V3 is a disjoint test-only TX profile with its own TRP3 magic, exact expected rate/bit/frame/length validation and `studio-pcm-v3` DCEP label. Wrong-version label stays reserved and does not become a control or PCM lane; malformed TRP3 on input is blocked, wrong-version enqueue fails. Native v2 capture source refuses v3. Existing v2 SCTP and browser duplex regression passed. The SPSC bounded packet-copy capacity accommodates 984-byte v3 payload but queue depth, expiry, 64 retained TSN cap, cwnd and reliable control reserve were not altered.

| Sample format | Packet frames v2 → v3 | Packets/s v2 → v3 | Wire packet bytes v2 → v3 | 64-packet span | Packet media interval |
|---|---:|---:|---:|---:|---:|
| 44.1 kHz 16-bit stereo | 120→240 | 367.5→183.75 | 504→984 | 174.15→348.30 ms | 2.72→5.44 ms |
| 48 kHz 24-bit stereo | 120→160 | 400→300 | 744→984 | 160→213.33 ms | 2.5→3.33 ms |

The 984-byte payload remains below 1024-byte SCTP payload limit/1200-byte session MTU; no codec compression, altered sample clock or bandwidth quality trade. Maximum additional packetization wait ~2.72ms or ~0.83ms respectively; if one datagram is lost its missing audio duration increases. Actual test capture batches are 10ms synthetic integer samples based on global sample index, so decoded samples match exactly independent of packet boundaries. The 8s stream source generated all 352800 or 384000 frames per channel. Exact v2→v3 wire bytes (without SCTP/DTLS/IP overhead) over 8s: 1481760→1446480 for 16-bit; 2380800→2361600 for 24-bit.

## Results (single paired runs, actual DTLS/SCTP with Chromium and loopback UDP proxy)

The delay interval specifies *one-way per datagram*; fixed 70ms means measured RTT141ms, burst case adds 70ms each way from proxy age4–6s to baseline35–45ms variable delay (estimated RTT210–230ms during the spike). Severe reorder is independent25–70ms per datagram. Injected0.5% encrypted-record loss is RNG per datagram, not identical media loss events across packet versions; compare frame coverage, not raw packet counts. Every case delivered all reliable control probes (171–175 each), zero corrupt/duplicate data, no stale/full/peer/control/DTLS rejects.

| Format | Proxy condition | v2 received frames | v3 received frames | v2 cwnd/flight rejects | v3 cwnd/flight rejects | v2/v3 max receiver arrival gap ms |
|---|---|---:|---:|---:|---:|---:|
| 44.1/16 | fixed140ms RTT | 352800 (100%) | 352800 (100%) | 0/0 | 0/0 | 10.5 /10.7 |
| 44.1/16 | severe reorder, no loss | 352800 (100%) | 352800 (100%) | 0/0 | 0/0 | 21.1 /29.1 |
| 44.1/16 | severe reorder,0.5% injected loss | 325440 (92.24%) | 351600 (99.66%) | 65/152 | 0/0 | 95.3 /28.1 |
| 44.1/16 | +70ms/dir delay spike | 331080 (93.84%) | 352800 (100%) | 0/181 | 0/0 | 70.9 /82.2 |
| 48/24 | fixed140ms RTT | 384000 (100%) | 384000 (100%) | 0/0 | 0/0 | 15.3 /11.7 |
| 48/24 | severe reorder, no loss | 384000 (100%) | 384000 (100%) | 0/0 | 0/0 | 18.6 /20.6 |
| 48/24 | severe reorder,0.5% injected loss | 323400 (84.22%) | 370080 (96.375%) | 140/353 | 0/74 | 156.4 /35.3 |
| 48/24 | +70ms/dir delay spike | 354600 (92.34%) | 375520 (97.79%) | 0/245 | 0/53 | 73.1 /78.5 |

Longer packets cut retained-flight pressure without raising the cap. 16-bit v3 eliminated pre-send rejects in these runs; 24-bit v3 still dropped some at real injected loss/spikes. Complete packet delivery under delay spike **does not imply glitch-free live playout**: arrival gaps remained ~80ms, and actual physical jitter buffering / clock alignment are separate issues. No evidence yet with concurrent H264 and Opus fallback or production devices. Next combine the controlled video workload on a dedicated test branch and repeat cases; only then consider a separately negotiated production version with matching capture/receiver implementations and explicit compatibility/consent regressions.
