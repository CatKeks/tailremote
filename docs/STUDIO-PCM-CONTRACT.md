# Studio PCM v2 wire contract — prototype only

This is an adapted, tested version of the earlier standalone fixed-frame PCM experiment. It defines the native C11 header and JavaScript encode/decode, explicit format selection helper, and a bounded packet reorder queue. **It does not modify a live TailRTC session, native audio capture, viewer playout, or microphone permissions. Upstream Opus is unchanged.** Do not install this expecting working PCM.

## Formats and payload

Stereo, signed little-endian integers: 16-bit (two bytes) or packed 24-bit (three bytes). Supported sample rates are 44,100 and 48,000 Hz. 120 stereo frames per packet (240 interleaved samples, L R). One packet covers 2.721 ms at 44.1 kHz or 2.5 ms at 48 kHz. Header + PCM payload is 504 bytes (16-bit) or 744 bytes (24-bit), within a conservative UDP-sized payload budget before transport overhead.

| Sample rate | Bits | Raw samples per direction | Header + samples per direction |
|---|---:|---:|---:|
| 44.1 kHz | 16 | 1.4112 Mbps | 1.48176 Mbps |
| 48 kHz | 16 | 1.536 Mbps | 1.6128 Mbps |
| 44.1 kHz | 24 | 2.1168 Mbps | 2.18736 Mbps |
| 48 kHz | 24 | 2.304 Mbps | 2.3808 Mbps |

Audio duplex doubles these numbers; transport/encryption, congestion control, voice, and video overhead are extra. No guarantee of delivery, real-time performance or DAC bit-perfectness. Integer values are exact over the codec. The separate quantizer rounds ties away from zero and saturates normalized values, rejects non-finite values, and does not apply dither or resampling.

## TRP2

All integer fields are unsigned little-endian except payload samples, which use signed two's complement.

| Offset | Length | Meaning |
|---:|---:|---|
| 0 | 4 | ASCII TRP2 (wire version 2) |
| 4 | 4 | packet sequence, modulo 2^32 |
| 8 | 4 | sample rate: 44100 or 48000 |
| 12 | 1 | channel count = 2 |
| 13 | 1 | format code: 2 = S16LE, 3 = S24LE |
| 14 | 2 | frame count = 120 |
| 16 | 8 | start frame count since the stream epoch, samples per channel, modulo 2^64 |
| 24 | 480/720 | 120 interleaved stereo frames |

Sample time accompanies sequence and remains exact past JavaScript's safe integer range. Version 1 float32 packets are intentionally incompatible and rejected. Decode takes an **already negotiated** expected format; no packet may trigger a sample-rate/bit-depth switch. The JavaScript helper selects the exact preferred profile only if both peers explicitly opted in, have v2 capability and list that format; otherwise it returns null (caller chooses existing Opus). This is a pure selection helper, not a live signaling handshake and not permission to open a microphone.

Queue rules: fixed frame duration/profile per stream epoch; accept bounded out-of-order packets only, reject incorrect frame positions, duplicates, stale packets or out-of-window arrivals; keep the initial reorder window bounded; output silence for a missing packet while advancing sample time. After an empty queue, prebuffer again without allowing replay. An authenticated higher-level session owner must reset the queue on a verified stream/format change or large discontinuity. Clock drift correction, adaptive jitter sizing, capture and render clocks and AV sync are **not** implemented here.

## Test commands

```sh
cc -std=c11 -Wall -Wextra -Werror -pedantic tests/media/pcm/pcm_wire.c -o /tmp/tr-studio-pcm-wire
/tmp/tr-studio-pcm-wire
STUDIO_PCM_NATIVE_FIXTURE=/tmp/tr-studio-pcm-wire node --test tests/*.test.mjs
cc -std=c11 -g -O1 -Wall -Wextra -Werror -pedantic -fsanitize=address,undefined -fno-omit-frame-pointer tests/media/pcm/pcm_wire.c -o /tmp/tr-studio-pcm-wire-san
ASAN_OPTIONS=detect_leaks=0 /tmp/tr-studio-pcm-wire-san
```

Local cloud Linux verification: native codec passed all four profiles; 63 JavaScript tests passed with no skips, including 12 new tests and C-to-JS/JS-to-C byte-level fixtures at all four profiles, clipping, invalid packets, negotiation, sequence and timestamp wrap, queue bounds. ASan/UBSan fixture passed with LeakSanitizer disabled because the sandbox traces processes; no dynamic allocation is used by the codec. Actual browser-to-host network integration and native Windows/macOS audio tests remain pending.

## Next transport work

Study SCTP stream selection and partial-reliability support in TailRTC: outbound unordered/no-retransmission support must be real, not inferred from a browser DataChannel declaration. Reserve a dedicated negotiated PCM stream, authentication/consent checks, stream identity, bounded queue and explicit lifecycle. Never send PCM packets through the keyboard/mouse parser. Keep control traffic independent. Add receive and send tests with reordering, loss, congestion and disconnect. Then wire native capture/playback and browser AudioWorklet, with availability and secure microphone permission checks. Resolve a genuine virtual audio input for remote application capture. Integrate timestamp calibration and eventually compare Studio/AV Sync and legacy Opus under real network conditions. No new recording or capture should start by default.
