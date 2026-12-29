# Experimental browser stereo PCM playout AudioWorklet

Parent: [native session queue](STUDIO-PCM-NATIVE-QUEUE.md), [5c0b696](https://github.com/CatKeks/tailremote/commit/5c0b69642fa2ebf4c9465886ef2827d43237a658), verified [CI](https://github.com/CatKeks/tailremote/actions/runs/52494886637). Device-independent browser playback component, still **not connected to the production viewer or any physical speaker/audio device**. No automatic audio permission, no microphone capture, no virtual input.

- `web/studio-pcm-playout-worklet.js` renders exact received signed PCM to WebAudio stereo Float32 (local DSP only; wire remains S16/S24). Each sample divides by the corresponding power-of-two signed scale. Actual render sample rate must match the explicitly negotiated rate (44.1 or 48 kHz); reject mismatch until validated rate conversion/drift control. Never silently play the wrong speed.
- Only explicitly authorized owner can enable a worklet instance. Independent bounded power-of-two packet slots (1–64, default 32), startup target (default 8), preserve sequence and exact uint64 sample positions across wrap, allow bounded initial reorder and reject malformed/stale/duplicate/out-of-window packets. Untrusted packets cannot reset the stream or enlarge the queue. Explicit owner rebase required on a large gap/discontinuity. Queue target is not a measured end-to-end latency.
- Preallocated PCM slots and current packet buffer; arbitrary render quantum lengths, no per-render packet/silence arrays or BigInt arithmetic in the render loop. During a missing packet output exactly 120 zero stereo frames and advance sample time; after empty, prebuffer again without replay. Mute renders zero while consuming media time; stop clears the state and is irreversible for that worklet instance. Never mix program and talkback without a separately approved route.
- Port accepts test/owner packet, mute, reset, stop and on-demand counters; no network or capture permission in the worklet. Initial bounded packet list supports an explicit prebuffer handoff. The existing PCM browser channel adapter is not yet connected to this worklet or the production UI.
- Remaining: actual live worklet MessagePort cadence and audio device playback, validated resampler when context/hardware rate differs, adaptive time alignment/clock drift and long-run latency metrics, secure explicit browser microphone input, native selected audio endpoint and real virtual input. Validate underrun recovery/epoch control at sustained network rate. No claim of bit-perfect DAC, A/V sync or cross-platform audio compatibility.

## Verification

Four local Node tests passed covering all four profile combinations, exact signed stereo output, packet/quantum and stream/sample wrap, loss/reorder/stale, bounded slot reuse, output silence/mute/rebase/irreversible stop, denied owner and rate mismatch.

Actual Chromium OfflineAudioContext regression is added to CI: load this AudioWorklet in a 2-channel context at exact sample rate, seed out-of-order packets around a wrapped uint64/uint32 stream position with a missing packet, render the entire buffer, compare every left/right sample to expected including missing frame and buffering silence, and verify unauthorized instance produces only zeros. No physical audio device is opened. Python/JS syntax verified locally; Chromium binary missing locally, The [browser playout CI](https://github.com/CatKeks/tailremote/actions/runs/52495440171) completed successfully: 72/72 Node tests and all five actual OfflineAudioContext/AudioWorklet sessions (four profiles at exact stereo output plus disabled all-zero output).

```sh
node --test tests/studio-pcm-playout.test.mjs
python3 tests/studio_pcm_playout_browser.py
```

Next: run and measure the actual live negotiated browser input/output path after explicit secure-context gesture and native host capture signaling, and validate OS-level target devices before even an experimental user installer.
