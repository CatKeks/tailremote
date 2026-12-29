// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Unit and synthetic integration smoke tests for Win32 HWND lifecycle, D3D11 swapchain,
// bounded queues, PCM 16/24-bit 44.1/48 kHz conversion, phase-separated audio underruns,
// separated A/V clocks, H.264 Annex-B synthesis, and ViewerSession.

#include "audio_ring_buffer.h"
#include "bounded_queue.h"
#include "d3d11_renderer.h"
#include "media_clock.h"
#include "metrics.h"
#include "pcm_converter.h"
#include "synthetic_generator.h"
#include "viewer_session.h"
#include "viewer_window.h"

#include <windows.h>
#include <objbase.h>

#include <cmath>
#include <cstdint>
#include <iostream>
#include <string>
#include <vector>

using namespace tailremote::viewer;

namespace {

int g_failures = 0;

#define EXPECT_TRUE(cond)                                                              \
    do {                                                                               \
        if (!(cond)) {                                                                 \
            std::cerr << "[FAIL] " << __FUNCTION__ << ":" << __LINE__ << " -> " #cond  \
                      << "\n";                                                         \
            ++g_failures;                                                              \
            return;                                                                    \
        }                                                                              \
    } while (0)

#define EXPECT_EQ(a, b)                                                                \
    do {                                                                               \
        if (!((a) == (b))) {                                                           \
            std::cerr << "[FAIL] " << __FUNCTION__ << ":" << __LINE__ << " -> " #a     \
                      << " (" << (a) << ") != " #b " (" << (b) << ")\n";               \
            ++g_failures;                                                              \
            return;                                                                    \
        }                                                                              \
    } while (0)

void TestWin32WindowLifecycleAndSwapchain() {
    ViewerWindow window;
    bool resize_seen = false;
    uint32_t resized_w = 0;
    uint32_t resized_h = 0;
    window.SetResizeCallback([&](uint32_t w, uint32_t h) {
        resize_seen = true;
        resized_w = w;
        resized_h = h;
    });

    // Real non-headless Win32 window creation (guards against WM_NCCREATE null-HWND bug).
    const bool created = window.Create(L"TailRemote Window Regression Test", 320, 240, true);
    if (!created) {
        std::cerr << "ViewerWindow::Create failed: " << window.LastErrorMessage() << "\n";
    }
    EXPECT_TRUE(created);
    EXPECT_TRUE(window.Handle() != nullptr);
    EXPECT_EQ(window.LastError(), 0u);
    EXPECT_TRUE(window.PumpMessages());

    // Attach D3D11Renderer to the real HWND swapchain (using WARP so CI without GPU can verify swapchain).
    D3D11Renderer renderer;
    EXPECT_TRUE(renderer.Initialize(window.Handle(), 320, 240, true));
    EXPECT_TRUE(!renderer.Info().is_headless);

    DecodedVideoFrame frame;
    frame.width = 320;
    frame.height = 240;
    frame.is_gpu_texture = false;
    GenerateSyntheticNv12Frame(320, 240, 1, frame.nv12_cpu_data);

    double render_us = 0.0;
    EXPECT_TRUE(renderer.RenderFrame(frame, render_us));
    EXPECT_TRUE(render_us >= 0.0);

    // Exercise WM_SIZE + swapchain resize.
    SetWindowPos(window.Handle(), nullptr, 0, 0, 480, 360, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    window.PumpMessages();
    EXPECT_TRUE(resize_seen);
    EXPECT_TRUE(renderer.Resize(resized_w, resized_h));
    EXPECT_TRUE(renderer.RenderFrame(frame, render_us));

    // Exercise WM_CLOSE and WM_NCDESTROY cleanup.
    PostMessageW(window.Handle(), WM_CLOSE, 0, 0);
    EXPECT_TRUE(!window.PumpMessages());
    EXPECT_TRUE(window.IsCloseRequested());

    renderer.Shutdown();
    window.Destroy();
    EXPECT_TRUE(window.Handle() == nullptr);

    // Re-creating a second window validates ERROR_CLASS_ALREADY_EXISTS handling.
    ViewerWindow second;
    EXPECT_TRUE(second.Create(L"TailRemote Window Second Instance", 320, 240, false));
    EXPECT_TRUE(second.Handle() != nullptr);
    second.Destroy();
    EXPECT_TRUE(second.Handle() == nullptr);

    std::cout << "[PASS] TestWin32WindowLifecycleAndSwapchain\n";
}

void TestBoundedQueueDropPoliciesAndShutdown() {
    BoundedQueue<int> q_old(3, QueueOverflowPolicy::DropOldest);
    bool evicted = false;
    EXPECT_TRUE(q_old.Push(1, &evicted) && !evicted);
    EXPECT_TRUE(q_old.Push(2, &evicted) && !evicted);
    EXPECT_TRUE(q_old.Push(3, &evicted) && !evicted);
    EXPECT_TRUE(q_old.Push(4, &evicted) && evicted);

    auto st = q_old.Stats();
    EXPECT_EQ(st.capacity, 3u);
    EXPECT_EQ(st.current_depth, 3u);
    EXPECT_EQ(st.peak_depth, 3u);
    EXPECT_EQ(st.dropped_count, 1u);

    auto a = q_old.TryPop();
    auto b = q_old.TryPop();
    auto c = q_old.TryPop();
    EXPECT_TRUE(a.has_value() && *a == 2);
    EXPECT_TRUE(b.has_value() && *b == 3);
    EXPECT_TRUE(c.has_value() && *c == 4);
    EXPECT_TRUE(!q_old.TryPop().has_value());

    BoundedQueue<int> q_new(2, QueueOverflowPolicy::DropNewest);
    EXPECT_TRUE(q_new.Push(10));
    EXPECT_TRUE(q_new.Push(20));
    EXPECT_TRUE(!q_new.Push(30));
    EXPECT_EQ(q_new.Stats().dropped_count, 1u);
    q_new.Shutdown();
    EXPECT_TRUE(!q_new.Push(40));
    EXPECT_TRUE(q_new.PopWait(10).has_value());
    EXPECT_TRUE(q_new.PopWait(10).has_value());
    EXPECT_TRUE(!q_new.PopWait(10).has_value());

    std::cout << "[PASS] TestBoundedQueueDropPoliciesAndShutdown\n";
}

void TestAudioRingBufferPhaseSeparatedUnderrunsAndOverflow() {
    StereoAudioRingBuffer ring(512);
    ring.Reset(512, 64);

    // 1. Startup phase (before prebuffer reaches 64 frames): silence attributed to startup, NOT steady-state.
    std::vector<float> out(128 * 2, 1.0f);
    bool underrun = false;
    AudioPlaybackPhase phase = AudioPlaybackPhase::SteadyState;
    EXPECT_EQ(ring.ReadFrames(out.data(), 128, &underrun, &phase), 0u);
    EXPECT_TRUE(underrun);
    EXPECT_TRUE(phase == AudioPlaybackPhase::Startup);
    EXPECT_EQ(ring.Stats().startup_underrun_events, 1u);
    EXPECT_EQ(ring.Stats().startup_underrun_frames, 128u);
    EXPECT_EQ(ring.Stats().steady_state_underrun_events, 0u);
    EXPECT_EQ(ring.Stats().drain_underrun_events, 0u);

    // 2. Prime with 100 frames (>= 64), then read 128 -> real steady-state underrun (28 frames).
    std::vector<float> in(100 * 2, 0.5f);
    EXPECT_EQ(ring.WriteFrames(in.data(), 100), 100u);
    EXPECT_EQ(ring.ReadFrames(out.data(), 128, &underrun, &phase), 100u);
    EXPECT_TRUE(underrun);
    EXPECT_TRUE(phase == AudioPlaybackPhase::SteadyState);
    EXPECT_EQ(ring.Stats().steady_state_underrun_events, 1u);
    EXPECT_EQ(ring.Stats().steady_state_underrun_frames, 28u);
    EXPECT_TRUE(std::fabs(out[0] - 0.5f) < 1e-5f);
    EXPECT_TRUE(std::fabs(out[100 * 2] - 0.0f) < 1e-5f);

    // 3. EOS drain phase: write 50 frames, signal EOS, read 128 -> 50 real + 78 drain tail frames.
    std::vector<float> tail(50 * 2, 0.25f);
    EXPECT_EQ(ring.WriteFrames(tail.data(), 50), 50u);
    ring.SignalEndOfStream();
    EXPECT_EQ(ring.ReadFrames(out.data(), 128, &underrun, &phase), 50u);
    EXPECT_TRUE(underrun);
    EXPECT_TRUE(phase == AudioPlaybackPhase::Drain);
    EXPECT_EQ(ring.Stats().drain_underrun_events, 1u);
    EXPECT_EQ(ring.Stats().drain_underrun_frames, 78u);

    // Verify totals equal exact sum of all three phases (nothing hidden).
    const AudioRingStats st = ring.Stats();
    EXPECT_EQ(st.underrun_events, st.startup_underrun_events + st.steady_state_underrun_events + st.drain_underrun_events);
    EXPECT_EQ(st.underrun_frames, st.startup_underrun_frames + st.steady_state_underrun_frames + st.drain_underrun_frames);
    EXPECT_EQ(st.underrun_events, 3u);
    EXPECT_EQ(st.underrun_frames, 128u + 28u + 78u);

    // 4. Overflow test: write 600 frames into 512-frame capacity -> 88 frames dropped.
    std::vector<float> big(600 * 2, 0.25f);
    ring.WriteFrames(big.data(), 600);
    EXPECT_EQ(ring.Stats().buffered_frames, 512u);
    EXPECT_EQ(ring.Stats().dropped_overflow_frames, 88u);

    std::cout << "[PASS] TestAudioRingBufferPhaseSeparatedUnderrunsAndOverflow\n";
}

void TestPcm16And24BitConversionsAndResampler() {
    const std::vector<float> src = {0.0f, 0.5f, -0.5f, 0.999f, -0.999f, 0.125f};
    const uint32_t frames = 3;

    // 16-bit LE roundtrip
    std::vector<uint8_t> bytes16;
    EncodeFloatStereoToPcm(src.data(), frames, AudioSampleFormat::PcmS16Le, bytes16);
    EXPECT_EQ(bytes16.size(), static_cast<size_t>(frames) * 2u * 2u);
    std::vector<float> dec16;
    EXPECT_TRUE(ConvertPcmToFloatStereo(bytes16.data(), bytes16.size(), AudioSampleFormat::PcmS16Le, frames, dec16));
    for (size_t i = 0; i < src.size(); ++i) {
        EXPECT_TRUE(std::fabs(dec16[i] - src[i]) < 1e-3f);
    }

    // 24-bit packed LE roundtrip (including negative sign-extension)
    std::vector<uint8_t> bytes24;
    EncodeFloatStereoToPcm(src.data(), frames, AudioSampleFormat::PcmS24Le, bytes24);
    EXPECT_EQ(bytes24.size(), static_cast<size_t>(frames) * 2u * 3u);
    std::vector<float> dec24;
    EXPECT_TRUE(ConvertPcmToFloatStereo(bytes24.data(), bytes24.size(), AudioSampleFormat::PcmS24Le, frames, dec24));
    for (size_t i = 0; i < src.size(); ++i) {
        EXPECT_TRUE(std::fabs(dec24[i] - src[i]) < 1e-5f);
    }

    // 24-in-32 LE roundtrip
    std::vector<uint8_t> bytes24_32;
    EncodeFloatStereoToPcm(src.data(), frames, AudioSampleFormat::PcmS24In32Le, bytes24_32);
    EXPECT_EQ(bytes24_32.size(), static_cast<size_t>(frames) * 2u * 4u);
    std::vector<float> dec24_32;
    EXPECT_TRUE(ConvertPcmToFloatStereo(
        bytes24_32.data(), bytes24_32.size(), AudioSampleFormat::PcmS24In32Le, frames, dec24_32));
    for (size_t i = 0; i < src.size(); ++i) {
        EXPECT_TRUE(std::fabs(dec24_32[i] - src[i]) < 1e-5f);
    }

    // Resampler 44.1 kHz -> 48 kHz ratio check
    StereoLinearResampler resampler;
    resampler.Configure(44100, 48000);
    std::vector<float> in441(441 * 2, 0.25f);
    std::vector<float> out48;
    resampler.Process(in441.data(), 441, out48);
    const size_t out_frames = out48.size() / 2u;
    EXPECT_TRUE(out_frames >= 478 && out_frames <= 482);

    std::cout << "[PASS] TestPcm16And24BitConversionsAndResampler\n";
}

void TestSeparatedAudioVideoClocks() {
    SeparatedAvClocks clocks;
    clocks.Reset();

    clocks.Video().MarkPresented(0, 1000000);
    clocks.Audio().MarkPresented(0, 1000000);

    clocks.Audio().MarkPresented(100000, 1100000);
    EXPECT_EQ(clocks.Audio().LastPresentedPtsUs(), 100000);
    EXPECT_EQ(clocks.Video().LastPresentedPtsUs(), 0);

    clocks.Video().MarkPresented(80000, 1100000);
    int64_t delta_us = 0;
    EXPECT_TRUE(clocks.TryComputeAvDeltaUs(1100000, delta_us));
    EXPECT_EQ(delta_us, -20000);

    clocks.Video().Reanchor(500000, 1200000);
    EXPECT_EQ(clocks.Audio().LastPresentedPtsUs(), 100000);
    EXPECT_EQ(clocks.Video().LastPresentedPtsUs(), 500000);

    std::cout << "[PASS] TestSeparatedAudioVideoClocks\n";
}

void TestSyntheticH264AnnexBAndAudioGeneration() {
    std::vector<uint8_t> nv12;
    GenerateSyntheticNv12Frame(320, 240, 7, nv12);
    EXPECT_EQ(nv12.size(), static_cast<size_t>(320 * 240 * 3 / 2));

    std::vector<uint8_t> annexb;
    EXPECT_TRUE(EncodeSyntheticH264IpcmAccessUnit(nv12.data(), 320, 240, 7, annexb));
    EXPECT_TRUE(annexb.size() > static_cast<size_t>(320 * 240 * 3 / 2));

    std::vector<uint8_t> nal_types;
    for (size_t i = 0; i + 4 < annexb.size(); ++i) {
        if (annexb[i] == 0x00 && annexb[i + 1] == 0x00 && annexb[i + 2] == 0x00 && annexb[i + 3] == 0x01) {
            nal_types.push_back(annexb[i + 4] & 0x1Fu);
            i += 4;
        }
    }
    EXPECT_EQ(nal_types.size(), 3u);
    EXPECT_EQ(nal_types[0], 7u);  // SPS
    EXPECT_EQ(nal_types[1], 8u);  // PPS
    EXPECT_EQ(nal_types[2], 5u);  // IDR slice

    for (size_t i = 4; i + 2 < annexb.size(); ++i) {
        if (annexb[i] == 0x00 && annexb[i + 1] == 0x00 && annexb[i + 2] == 0x00) {
            EXPECT_TRUE(i + 3 < annexb.size() && annexb[i + 3] == 0x01);
        }
    }

    const uint32_t rates[2] = {44100, 48000};
    const AudioSampleFormat fmts[2] = {AudioSampleFormat::PcmS16Le, AudioSampleFormat::PcmS24Le};
    for (uint32_t sr : rates) {
        for (AudioSampleFormat fmt : fmts) {
            const uint32_t frames = sr / 100u;
            AudioPacket pkt = GenerateSyntheticAudioPacket(sr, fmt, frames * 5, frames, 5, sr * 2);
            EXPECT_EQ(pkt.frame_count, frames);
            EXPECT_EQ(pkt.pcm_bytes.size(), static_cast<size_t>(frames) * 2u * BytesPerSample(fmt));
            std::vector<float> decoded;
            EXPECT_TRUE(ConvertPcmToFloatStereo(pkt.pcm_bytes.data(), pkt.pcm_bytes.size(), fmt, frames, decoded));
            double energy = 0.0;
            for (float s : decoded) {
                EXPECT_TRUE(std::fabs(s) <= 0.5f);
                energy += static_cast<double>(s) * s;
            }
            EXPECT_TRUE(energy > 0.1);
        }
    }

    std::cout << "[PASS] TestSyntheticH264AnnexBAndAudioGeneration\n";
}

void TestViewerSessionHeadlessSyntheticSmoke() {
    const HRESULT com_hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);

    ViewerSession session;
    VideoStreamConfig vcfg;
    vcfg.width = 320;
    vcfg.height = 240;
    vcfg.fps_num = 30;
    vcfg.fps_den = 1;
    vcfg.decode_preference = DecodePreference::AutoHardwareThenSoftware;
    vcfg.encoded_queue_capacity = 8;
    vcfg.decoded_queue_capacity = 3;

    AudioStreamConfig acfg;
    acfg.sample_rate = 48000;
    acfg.channels = 2;
    acfg.format = AudioSampleFormat::PcmS24Le;
    acfg.ring_buffer_capacity_ms = 120;
    acfg.prebuffer_ms = 20;
    acfg.backend = AudioBackendMode::NullPacedCiOnly;

    EXPECT_TRUE(session.ConfigureVideo(vcfg));
    EXPECT_TRUE(session.ConfigureAudio(acfg));

    ViewerSessionOptions sopts;
    sopts.hwnd = nullptr;
    sopts.viewport_width = 320;
    sopts.viewport_height = 240;
    sopts.force_warp = true;
    sopts.allow_missing_mf_decoder = true;

    EXPECT_TRUE(session.Start(sopts));

    SyntheticTestConfig scfg;
    scfg.width = 320;
    scfg.height = 240;
    scfg.fps = 30;
    scfg.duration_seconds = 1.0;
    scfg.audio_sample_rate = 48000;
    scfg.audio_format = AudioSampleFormat::PcmS24Le;
    scfg.encoder_mode = SyntheticEncoderMode::ForcePureCppIpcm;
    scfg.pace_realtime = true;

    SyntheticTransportSource source(scfg);
    EXPECT_TRUE(source.Start(session));

    const int64_t deadline_us = NowMonotonicUs() + 3000000LL;
    int64_t finish_us = 0;
    while (NowMonotonicUs() < deadline_us) {
        session.PumpVideoRender();
        if (source.IsFinished()) {
            if (finish_us == 0) {
                finish_us = NowMonotonicUs();
            }
            if (session.IsDrained() || (NowMonotonicUs() - finish_us) > 250000LL) {
                break;
            }
        }
        Sleep(2);
    }

    source.Stop();
    const ViewerMetricsSnapshot snap = session.GetMetricsSnapshot();
    session.Stop();

    if (SUCCEEDED(com_hr)) {
        CoUninitialize();
    }

    std::cout << FormatMetricsHuman(snap);

    // Must never falsely claim physical hardware verification in headless/WARP/null CI mode.
    EXPECT_TRUE(!snap.physical_hw_verified);
    EXPECT_EQ(snap.video_source_frames_generated, 30u);
    EXPECT_EQ(snap.video_packets_submitted, 30u);
    EXPECT_TRUE(snap.audio_packets_submitted >= 80);
    EXPECT_TRUE(snap.audio_frames_rendered > 0);
    EXPECT_EQ(
        snap.audio_underrun_events,
        snap.audio_underrun_startup_events + snap.audio_underrun_steady_state_events + snap.audio_underrun_drain_events);
    if (snap.active_decode_path != ActiveDecodePath::Unavailable) {
        EXPECT_TRUE(snap.video_frames_decoded > 0);
        EXPECT_TRUE(snap.video_frames_rendered > 0);
    }

    std::cout << "[PASS] TestViewerSessionHeadlessSyntheticSmoke\n";
}

}  // namespace

int main() {
    TestWin32WindowLifecycleAndSwapchain();
    TestBoundedQueueDropPoliciesAndShutdown();
    TestAudioRingBufferPhaseSeparatedUnderrunsAndOverflow();
    TestPcm16And24BitConversionsAndResampler();
    TestSeparatedAudioVideoClocks();
    TestSyntheticH264AnnexBAndAudioGeneration();
    TestViewerSessionHeadlessSyntheticSmoke();

    if (g_failures > 0) {
        std::cerr << "Total test failures: " << g_failures << "\n";
        return 1;
    }
    std::cout << "All native viewer unit and synthetic smoke tests passed.\n";
    return 0;
}
