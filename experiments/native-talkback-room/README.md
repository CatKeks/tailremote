# Native Studio Talkback room laboratory

This is an isolated in-process experiment. No app, driver, uploaded recording,
real microphone, camera, system audio, screen, remote input, socket or service
is opened. Every input is mathematical synthetic samples. No production host,
browser PCM transport, native QUIC build or release is modified. Run:

```sh
cd experiments/native-talkback-room
cargo test --locked --release -- --nocapture
```

## Model

- Voice: 48 kHz mono, 20 ms / 960 samples, real libopus 32 kb/s CBR for
  both generated uplink and mix-minus downlink. Pinned `opus 0.4.0` and
  `opusic-sys 0.7.6` from the existing native hybrid lab. The deployment
  program lane stays separate; its PCM/Opus selection is not a voice setting.
- Explicit consent is per participant. Joining/rejoining starts muted,
  selecting a local source grants nothing. Local enable gets a fresh exact
  membership/microphone epoch and creates new codec state. Local stop/mute,
  source change, disconnect or revoke purges queued voice for that exact
  authorization; delayed old packets/stop cannot reactivate or revoke a
  fresh membership. Encoder initialization or generation failure also
  revokes the exact active epoch immediately, including queued voice; never
  lose the sole consent token before purging. Listener-specific gain/mute is
  independent of speaking.
- Host decodes each authorized source once; its per-listener mix excludes
  self and includes only current other sources at receiver-specific gain.
  Missing audio is zero, not misleading recovery. Potential peaks saturate.
  Maximum 8 sources × 3 frame slots, no unbounded queue, no replay/reordering
  across stateful decoder; the 3-member test uses precise fixture ticks.
- Each mixed frame and encoded voice datagram is tagged by exact recipient,
  tick and room revision. No queued outbound voice is held by the lab
  dispatcher: encode synchronously at send, decode at reception, check
  again at final playout. Fresh codec state on revision/gap prevents old
  speaker history escaping across an in-process revoke. No bytes with no
  other active contributors. Already emitted and already-played media
  cannot be recalled.
- A pure candidate selection prioritizes authorized Talkback over Program,
  and Control over both. It is an integration contract, not a live network
  QoS test; a real packet scheduler needs measured fairness and congestion
  behavior. Program PCM/stereo Opus test fixture is independent.

## Integration boundary and limits

The earlier [reverse-mic experiment](https://github.com/CatKeks/tailremote/blob/2041a734dd85c0d1045edd06c6316e236fdc57b9/docs/STUDIO-PCM-WINDOWS-MIC.md)
used a separate explicit permission and exact local virtual destination. It
is a different feature (remote-app microphone input). This lab does not
open or inject into that virtual endpoint; it carries permission, separate
track, no auto-start, queue retirement and local-only source identity
lessons into a distinct room conversation lane.

The eventual native Studio host uses authenticated room membership and
explicit local microphone selection/consent. The host can route a separate
Voice track through the native transport, with separate stream/packet kind,
bounded fresh datagrams, receiver-local gain/playout and no insertion into
the exported DAW/program audio lane. Real network consent events need
authenticated control, unique room/session identity, independent peer
identity, generation fences at queue, codec and OS output boundaries,
ordering/clock-offset and loss handling. The toy local `Origin` and leases
are not authentication tokens and must never be accepted from untrusted
peer payloads as permission. Shared in-process (same Room) validation in
this fixture is not instantaneous revocation across actual remote machines.
Network packets already emitted and live hardware buffers need their own
bounded deadline/flush policy. Ingress model deliberately drops older
reordered packets; no WAN/jitter test or echo cancellation is claimed.

This proves only the synthetic software route. Real OS microphones,
device selection, echo cancellation, physical speakers/headphones,
room service/discovery, network integration, timing/acoustic behavior,
driver, UI and interoperability with the current app remain future work.
In particular program loopback capture of the OS mixer can pick up
locally played voice unless a future endpoint/application route excludes
it; the isolated software bus does not prove physical mix-minus.


## Verified checkpoint

Exact tested source: [`57eac0cefb162f9b579e12f9f516ba13f70698ae`](https://github.com/CatKeks/tailremote/commit/57eac0cefb162f9b579e12f9f516ba13f70698ae).
[CI run 52621011589](https://github.com/CatKeks/tailremote/actions/runs/52621011589):
Windows 2022 Release (job 162835246678), Ubuntu 24.04 Release and Debug
(job 162835246527), all green. **10/10 tests per run**, 3 codec-failure unit
regressions plus 7 actual integration tests. Rust 1.100.1, pinned crate
graph fetched with `--locked`, actual bundled **libopus 1.6.1**.

The first isolated run at `9453c8b9` had 7/7 passing, but independent code
review identified a real exceptional-path failure: a local codec error
could clear the only local permit before revoking the room's pending
voice. This was fixed in `cb67f83b`; the final cumulative run exercises
real pending Opus plus forced codec error, wrong generated shape, and
fresh encoder-initialization failure. All revoke exact active grant,
purge queued voice, invalidate earlier mix and deny stale reactivation.

| Test | Result |
| --- | --- |
| Three-member route | 160 ticks × three uplinks and three mix-minus downlinks, 80 bytes per packet; 38,400 bytes each direction and 460,800 real decoded mono samples total (3.2 s per listener) |
| One active speaker | zero self contributor/samples/downlink bytes; identical real downlink payload and decoded samples for both other listeners; no bytes before consent |
| Three distinct mathematical tones | after host + client lossy Opus stages, minimum self-frequency exclusion 59.82 dB (Windows), 59.91 dB (Ubuntu) relative to weaker wanted tone; 14 dB test floor. Host mix exclusion 61.71–69.27 dB. Spectral measurements are synthetic, not acoustic echo-cancellation or isolation guarantees |
| Gain and revoke | listener-only 0.25 gain exact against independent current decoded source, zero-gain listener mute leaves other listener unaffected; fresh vs reused downstream codecs byte/sample equal after revoke |
| Safety and bounds | 3 slots/source (60 ms of samples, not measured latency), wrong sender/epoch/sequence/time, replay, invalid packet structure/stereo/duration rejected; missing packet zero; no auto re-enable on rejoin |
| Program independence | 24 ticks separately encoded stereo PCM/real Opus fixture bytes identical to independent reference across mode transitions; 17 authorized Talkback packets and abstract priority Control > Voice > Program |

No real voice capture, wave/audio file, external recipient or socket was
used. No application installer is produced by this lab. The measured
fixture duration is not end-to-end delay; physical and network validation
remain unperformed.
