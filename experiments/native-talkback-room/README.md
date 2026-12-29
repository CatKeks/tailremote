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
