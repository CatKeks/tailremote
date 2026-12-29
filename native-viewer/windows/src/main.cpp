// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Standalone native Windows x64 viewer executable with reproducible synthetic test mode.

#include "metrics.h"
#include "synthetic_generator.h"
#include "viewer_session.h"
#include "viewer_window.h"

#include <windows.h>
#include <objbase.h>
#include <timeapi.h>

#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <sstream>
#include <string>

using namespace tailremote::viewer;

namespace {

struct CliOptions {
    bool show_help = false;
    bool headless = false;
    bool ci_smoke = false;
    bool force_warp = false;
    uint32_t width = 1280;
    uint32_t height = 720;
    uint32_t fps = 60;
    double duration_sec = 4.0;
    DecodePreference decode_pref = DecodePreference::AutoHardwareThenSoftware;
    uint32_t audio_rate = 48000;
    AudioSampleFormat audio_format = AudioSampleFormat::PcmS24Le;
    AudioBackendMode audio_backend = AudioBackendMode::WasapiSharedEvent;
    SyntheticEncoderMode encoder_mode = SyntheticEncoderMode::AutoMfThenIpcm;
    std::string json_report_path;
};

void PrintUsage() {
    std::cout
        << "TailRemote Native Windows x64 Viewer Prototype (AGPL-3.0)\n"
        << "Runs a reproducible local synthetic H.264 + stereo PCM audio test.\n"
        << "No network sockets or ports are opened.\n\n"
        << "Usage: tailremote-native-viewer.exe [options]\n"
        << "  --synthetic-test              Run local synthetic H.264 + PCM test (default)\n"
        << "  --duration-sec <N>            Test duration in seconds (default: 4.0)\n"
        << "  --width <W>                   Video width, multiple of 16 (default: 1280)\n"
        << "  --height <H>                  Video height, multiple of 16 (default: 720)\n"
        << "  --fps <N>                     Video frame rate (default: 60)\n"
        << "  --decode-mode auto|software   Prefer D3D11 HW decode or force SW CPU (default: auto)\n"
        << "  --audio-rate 48000|44100      Synthetic PCM sample rate in Hz (default: 48000)\n"
        << "  --audio-bits 16|24|24in32     Synthetic PCM bit depth (default: 24)\n"
        << "  --audio-backend wasapi|null   Audio backend (default: wasapi; null is CI-only)\n"
        << "  --synthetic-encoder auto|mf|ipcm  H.264 synthetic generator mode (default: auto)\n"
        << "  --headless                    Use offscreen D3D11 target without Win32 window\n"
        << "  --windowed                    Force Win32 window swapchain (overrides --headless/--ci-smoke)\n"
        << "  --force-warp                  Force D3D11 WARP software adapter\n"
        << "  --ci-smoke                    Headless CI smoke preset (WARP/null audio, non-physical)\n"
        << "  --json-report <path>          Write structured JSON telemetry report to file\n"
        << "  -h, --help                    Show this help message\n";
}

bool ParseArgs(int argc, char** argv, CliOptions& opts) {
    for (int i = 1; i < argc; ++i) {
        const std::string arg = argv[i];
        auto need_val = [&](const char* flag) -> const char* {
            if (i + 1 >= argc) {
                std::cerr << "Missing value for " << flag << "\n";
                return nullptr;
            }
            return argv[++i];
        };

        if (arg == "-h" || arg == "--help") {
            opts.show_help = true;
            return true;
        } else if (arg == "--synthetic-test") {
            // Default mode
        } else if (arg == "--headless") {
            opts.headless = true;
        } else if (arg == "--windowed") {
            opts.headless = false;
        } else if (arg == "--force-warp") {
            opts.force_warp = true;
        } else if (arg == "--ci-smoke") {
            opts.ci_smoke = true;
            opts.headless = true;
            opts.audio_backend = AudioBackendMode::NullPacedCiOnly;
            opts.encoder_mode = SyntheticEncoderMode::ForcePureCppIpcm;
            opts.width = 320;
            opts.height = 240;
            opts.fps = 30;
            opts.duration_sec = 2.0;
        } else if (arg == "--duration-sec") {
            const char* v = need_val("--duration-sec");
            if (!v) return false;
            opts.duration_sec = std::atof(v);
        } else if (arg == "--width") {
            const char* v = need_val("--width");
            if (!v) return false;
            opts.width = static_cast<uint32_t>(std::atoi(v));
        } else if (arg == "--height") {
            const char* v = need_val("--height");
            if (!v) return false;
            opts.height = static_cast<uint32_t>(std::atoi(v));
        } else if (arg == "--fps") {
            const char* v = need_val("--fps");
            if (!v) return false;
            opts.fps = static_cast<uint32_t>(std::atoi(v));
        } else if (arg == "--decode-mode") {
            const char* v = need_val("--decode-mode");
            if (!v) return false;
            const std::string mode = v;
            if (mode == "auto") {
                opts.decode_pref = DecodePreference::AutoHardwareThenSoftware;
            } else if (mode == "software") {
                opts.decode_pref = DecodePreference::ForceSoftware;
            } else {
                std::cerr << "Invalid --decode-mode: " << mode << "\n";
                return false;
            }
        } else if (arg == "--audio-rate") {
            const char* v = need_val("--audio-rate");
            if (!v) return false;
            opts.audio_rate = static_cast<uint32_t>(std::atoi(v));
        } else if (arg == "--audio-bits") {
            const char* v = need_val("--audio-bits");
            if (!v) return false;
            const std::string bits = v;
            if (bits == "16") {
                opts.audio_format = AudioSampleFormat::PcmS16Le;
            } else if (bits == "24") {
                opts.audio_format = AudioSampleFormat::PcmS24Le;
            } else if (bits == "24in32") {
                opts.audio_format = AudioSampleFormat::PcmS24In32Le;
            } else {
                std::cerr << "Invalid --audio-bits: " << bits << "\n";
                return false;
            }
        } else if (arg == "--audio-backend") {
            const char* v = need_val("--audio-backend");
            if (!v) return false;
            const std::string backend = v;
            if (backend == "wasapi") {
                opts.audio_backend = AudioBackendMode::WasapiSharedEvent;
            } else if (backend == "null") {
                opts.audio_backend = AudioBackendMode::NullPacedCiOnly;
            } else {
                std::cerr << "Invalid --audio-backend: " << backend << "\n";
                return false;
            }
        } else if (arg == "--synthetic-encoder") {
            const char* v = need_val("--synthetic-encoder");
            if (!v) return false;
            const std::string enc = v;
            if (enc == "auto") {
                opts.encoder_mode = SyntheticEncoderMode::AutoMfThenIpcm;
            } else if (enc == "mf") {
                opts.encoder_mode = SyntheticEncoderMode::ForceMfEncoder;
            } else if (enc == "ipcm") {
                opts.encoder_mode = SyntheticEncoderMode::ForcePureCppIpcm;
            } else {
                std::cerr << "Invalid --synthetic-encoder: " << enc << "\n";
                return false;
            }
        } else if (arg == "--json-report") {
            const char* v = need_val("--json-report");
            if (!v) return false;
            opts.json_report_path = v;
        } else {
            std::cerr << "Unknown argument: " << arg << "\n";
            return false;
        }
    }
    return true;
}

std::wstring BuildWindowTitle(const ViewerMetricsSnapshot& s) {
    std::wostringstream ws;
    ws << std::fixed << std::setprecision(1);
    ws << L"TailRemote Native Viewer | "
       << (s.active_decode_path == ActiveDecodePath::HardwareD3D11 ? L"D3D11 HW" : L"CPU SW")
       << L" | FPS: " << s.achieved_video_fps
       << L" | Dec: " << (s.decode_time_us.avg_us / 1000.0) << L"ms"
       << L" | Ren: " << (s.render_time_us.avg_us / 1000.0) << L"ms"
       << L" | Steady UR: " << s.audio_underrun_steady_state_events
       << L" (tot " << s.audio_underrun_events << L")"
       << L" | A/V: " << (s.av_clock_delta_us.avg_us / 1000.0) << L"ms";
    return ws.str();
}

}  // namespace

int main(int argc, char** argv) {
    CliOptions opts;
    if (!ParseArgs(argc, argv, opts)) {
        PrintUsage();
        return 2;
    }
    if (opts.show_help) {
        PrintUsage();
        return 0;
    }

    const HRESULT com_hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    timeBeginPeriod(1);

    ViewerWindow window;
    HWND hwnd = nullptr;
    if (!opts.headless) {
        if (!window.Create(L"TailRemote Native Windows Viewer Prototype", opts.width, opts.height)) {
            std::cerr << "Failed to create Win32 window: " << window.LastErrorMessage() << "\n";
            timeEndPeriod(1);
            if (SUCCEEDED(com_hr)) CoUninitialize();
            return 1;
        }
        hwnd = window.Handle();
    }

    VideoStreamConfig vcfg;
    vcfg.codec = VideoCodec::H264AnnexB;
    vcfg.width = opts.width & ~15u;
    vcfg.height = opts.height & ~15u;
    vcfg.fps_num = opts.fps > 0 ? opts.fps : 60;
    vcfg.fps_den = 1;
    vcfg.decode_preference = opts.decode_pref;
    vcfg.encoded_queue_capacity = 8;
    vcfg.decoded_queue_capacity = 3;

    AudioStreamConfig acfg;
    acfg.sample_rate = opts.audio_rate;
    acfg.channels = 2;
    acfg.format = opts.audio_format;
    acfg.ring_buffer_capacity_ms = 120;
    acfg.prebuffer_ms = 20;
    acfg.packet_queue_capacity = 32;
    acfg.backend = opts.audio_backend;

    ViewerSession session;
    if (!session.ConfigureVideo(vcfg) || !session.ConfigureAudio(acfg)) {
        std::cerr << "Invalid video or audio stream configuration.\n";
        timeEndPeriod(1);
        if (SUCCEEDED(com_hr)) CoUninitialize();
        return 2;
    }

    if (!opts.headless) {
        window.SetResizeCallback([&session](uint32_t w, uint32_t h) {
            session.OnViewportResized(w, h);
        });
    }

    ViewerSessionOptions session_opts;
    session_opts.hwnd = hwnd;
    session_opts.viewport_width = vcfg.width;
    session_opts.viewport_height = vcfg.height;
    session_opts.force_warp = opts.force_warp;
    session_opts.allow_missing_mf_decoder = opts.ci_smoke;

    if (!session.Start(session_opts)) {
        const ViewerMetricsSnapshot fail_snap = session.GetMetricsSnapshot();
        std::cerr << "Failed to start ViewerSession.\n" << FormatMetricsHuman(fail_snap);
        timeEndPeriod(1);
        if (SUCCEEDED(com_hr)) CoUninitialize();
        return 1;
    }

    SyntheticTestConfig synth_cfg;
    synth_cfg.width = vcfg.width;
    synth_cfg.height = vcfg.height;
    synth_cfg.fps = vcfg.fps_num;
    synth_cfg.duration_seconds = opts.duration_sec;
    synth_cfg.audio_sample_rate = acfg.sample_rate;
    synth_cfg.audio_format = acfg.format;
    synth_cfg.encoder_mode = opts.encoder_mode;
    synth_cfg.pace_realtime = true;

    SyntheticTransportSource source(synth_cfg);
    session.SetCallbacks(ViewerControlCallbacks{
        [&source](const std::string& reason) { source.RequestKeyframe(reason); },
        nullptr});

    source.Start(session);

    const int64_t start_us = NowMonotonicUs();
    const int64_t max_run_us = static_cast<int64_t>((opts.duration_sec + 2.5) * 1000000.0);
    int64_t last_hud_update_us = start_us;
    int64_t finished_at_us = 0;

    while (true) {
        if (!opts.headless && !window.PumpMessages()) {
            break;
        }
        const bool rendered = session.PumpVideoRender();

        const int64_t now_us = NowMonotonicUs();
        if (!opts.headless && (now_us - last_hud_update_us) >= 250000) {
            window.SetTitle(BuildWindowTitle(session.GetMetricsSnapshot()));
            last_hud_update_us = now_us;
        }

        if (source.IsFinished()) {
            if (finished_at_us == 0) {
                finished_at_us = now_us;
            }
            // Exit immediately once video decode/render queues and audio ring buffer have drained,
            // avoiding artificial post-EOS silence callbacks while capping drain wait at 250 ms.
            if (session.IsDrained() || (now_us - finished_at_us) >= 250000) {
                break;
            }
        }
        if ((now_us - start_us) >= max_run_us) {
            break;
        }
        if (!rendered) {
            Sleep(1);
        }
    }

    source.Stop();
    const ViewerMetricsSnapshot snapshot = session.GetMetricsSnapshot();
    session.Stop();
    window.Destroy();

    std::cout << "Synthetic H.264 generator: " << source.ActiveEncoderName()
              << " (source_frames=" << source.SourceVideoFramesGenerated()
              << ", emitted_au=" << source.VideoAccessUnitsEmitted()
              << ", encoder_drained=" << source.EncoderDrainedFrames() << ")\n";
    std::cout << FormatMetricsHuman(snapshot);

    if (!opts.json_report_path.empty()) {
        std::ofstream ofs(opts.json_report_path, std::ios::binary | std::ios::trunc);
        if (!ofs) {
            std::cerr << "Failed to write JSON report to " << opts.json_report_path << "\n";
            timeEndPeriod(1);
            if (SUCCEEDED(com_hr)) CoUninitialize();
            return 1;
        }
        ofs << FormatMetricsJson(snapshot);
    }

    timeEndPeriod(1);
    if (SUCCEEDED(com_hr)) {
        CoUninitialize();
    }

    // Smoke-test assertions: packets must have been submitted and audio rendered;
    // when MF decoder is available, decoded & rendered frames must be > 0.
    if (snapshot.video_packets_submitted == 0 || snapshot.audio_packets_submitted == 0 ||
        snapshot.audio_frames_rendered == 0) {
        std::cerr << "Verification failed: expected non-zero video/audio pipeline activity.\n";
        return 3;
    }
    if (snapshot.active_decode_path != ActiveDecodePath::Unavailable &&
        (snapshot.video_frames_decoded == 0 || snapshot.video_frames_rendered == 0)) {
        std::cerr << "Verification failed: MF decoder was active but produced 0 rendered frames.\n";
        return 4;
    }
    return 0;
}
