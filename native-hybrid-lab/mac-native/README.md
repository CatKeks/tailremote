# Device-free native macOS QUIC viewer laboratory

Experimental branch from the verified independent-process Mac QUIC host test. Use only its synthetic local host. There is no physical capture, speaker, microphone, system audio, remote LAN, UI, discovery, or room integration.

Pipeline: independent child process (synthetic H264 + PCM + protected Opus) -> localhost authenticated QUIC -> existing deadline receiver and bounded dispatcher -> device-free Mac bridge -> actual VideoToolbox H264 decode -> CoreGraphics bitmap rendering and manually driven Apple GenericOutput AudioUnit. A 120 ms preroll and bounded 500 ms ring are for this fixture only. 120-frame chunks are paced against the monotonic clock, and video presentation is gated to the rendered audio frame position, not arrival time. The frame-clock skew is an end-to-end software-sink measure, **not physical A/V latency**. No output device is opened or started.

Gate: 3 seconds clean 48k16 PCM (144000 frames, 90 video frames) and 6 seconds hybrid 44.1k16 (264600, 180). Clean PCM host digest, actual rendered-vs-admitted byte hash in both cases, precise frame totals, no output underruns, bounded queues, stale epoch rejection, and the fixture's transitions to Opus and back. The impaired fixture intentionally suppresses selected PCM/Opus packets before the QUIC send; it does not simulate physical WAN conditions. A PPM final synthetic rendered frame, per-case JSON, logs and Mach-O load commands are archived on CI.

Run on a Mac with Xcode CLI and Rust, from repository root:

```sh
export MACOSX_DEPLOYMENT_TARGET=13.0
mkdir -p native-hybrid-lab/mac-native/build /tmp/tailremote-mac-report
clang++ -std=c++17 -O2 -Wall -Wextra -mmacosx-version-min=13.0 -c native-hybrid-lab/mac-native/viewer.cpp -o native-hybrid-lab/mac-native/build/viewer.o
ar rcs native-hybrid-lab/mac-native/build/libtrv_mac_native.a native-hybrid-lab/mac-native/build/viewer.o
cd native-hybrid-lab
export RUSTFLAGS="-L native=$PWD/mac-native/build"
cargo build --locked --release --features mac-native-viewer --bin tailremote-loopback-host --bin tailremote-mac-native-lab
target/release/tailremote-mac-native-lab "$PWD/target/release/tailremote-loopback-host" /tmp/tailremote-mac-report
```

CI runs on macOS 15 ARM64/x86_64; the 13.0 minimum is checked in load commands, not proof of actual Ventura runtime. This is not a distributable signed viewer. It must still be integrated into a native window and actual device routing with consent, plus physical Intel Mac and real network tests. No recording or talkback is added here.

Only the explicit lab CLI enables the renderer; no installed application entry point changes. Its `mac-native-viewer` feature leaves the existing `loopback` build/test entry points independent of the Apple platform bridge.

Video decoding and audio-clock presentation use distinct workers. The combined raw/decoded/in-flight video bound is 24, including at most eight decoded frames waiting for presentation. Hosted CI explicitly selects the software VideoToolbox decoder; hardware acceleration is out of scope. Native failure counters and decoder timing are retained on failure rather than treating an incomplete report as success.

Cold software VideoToolbox decoding on the Intel hosted VM took 1.51 s for the very first frame, filling the unchanged 24-frame bound before any picture was produced. To move that one-time cost outside streaming, the explicit lab CLI generates a separate gray IDR, primes the decoder before PLAY, and discards its image (never counts or displays it). The actual moving-band source remains supplied solely by the independent host. Each case reports `decoder_prime_us` and requires compatible session reuse; the frame clock, queue, exact PCM and video count gates remain unchanged.
