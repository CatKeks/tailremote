// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "wasapi_audio_output.h"

#include <avrt.h>
#include <mmreg.h>
#include <objbase.h>
#include <propidl.h>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstring>
#include <sstream>

#ifndef AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
#define AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM 0x80000000
#endif

#ifndef AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
#define AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY 0x08000000
#endif

namespace tailremote::viewer {

namespace {

constexpr GUID kSubtypePcm = {
    0x00000001, 0x0000, 0x0010, {0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71}};

constexpr GUID kSubtypeIeeeFloat = {
    0x00000003, 0x0000, 0x0010, {0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71}};

// Standard Windows PKEY_Device_FriendlyName without requiring INITGUID linkage.
constexpr PROPERTYKEY kPkeyDeviceFriendlyName = {
    {0xa45c254e, 0xdf1c, 0x4efd, {0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0}}, 14};

std::string WideToUtf8(const wchar_t* wide) {
    if (!wide || !*wide) {
        return {};
    }
    const int needed = WideCharToMultiByte(CP_UTF8, 0, wide, -1, nullptr, 0, nullptr, nullptr);
    if (needed <= 1) {
        return {};
    }
    std::string out(static_cast<size_t>(needed - 1), '\0');
    WideCharToMultiByte(CP_UTF8, 0, wide, -1, out.data(), needed, nullptr, nullptr);
    return out;
}

std::string HResultHex(HRESULT hr) {
    std::ostringstream os;
    os << "0x" << std::hex << std::uppercase << static_cast<uint32_t>(hr);
    return os.str();
}

std::string FormatRequestedString(const AudioStreamConfig& cfg) {
    std::ostringstream os;
    os << cfg.sample_rate << "Hz/" << ValidBitsPerSample(cfg.format) << "bit/"
       << cfg.channels << "ch (" << ToString(cfg.format) << ")";
    return os.str();
}

std::string DescribeWaveFormat(const WAVEFORMATEX* wfx) {
    if (!wfx) {
        return "(null)";
    }
    std::ostringstream os;
    os << wfx->nSamplesPerSec << "Hz/" << wfx->wBitsPerSample << "bit/" << wfx->nChannels << "ch";
    if (wfx->wFormatTag == WAVE_FORMAT_IEEE_FLOAT) {
        os << " (float32)";
    } else if (wfx->wFormatTag == WAVE_FORMAT_PCM) {
        os << " (pcm)";
    } else if (wfx->wFormatTag == WAVE_FORMAT_EXTENSIBLE && wfx->cbSize >= 22) {
        const auto* ext = reinterpret_cast<const WAVEFORMATEXTENSIBLE*>(wfx);
        if (IsEqualGUID(ext->SubFormat, kSubtypeIeeeFloat)) {
            os << " (extensible float32)";
        } else if (IsEqualGUID(ext->SubFormat, kSubtypePcm)) {
            os << " (extensible pcm valid=" << ext->Samples.wValidBitsPerSample << "bit)";
        } else {
            os << " (extensible other)";
        }
    }
    return os.str();
}

bool DetectWaveFormatEncoding(const WAVEFORMATEX* wfx, WasapiOutputEncoding& out_enc) {
    if (!wfx) {
        return false;
    }
    if (wfx->wFormatTag == WAVE_FORMAT_IEEE_FLOAT && wfx->wBitsPerSample == 32) {
        out_enc = WasapiOutputEncoding::Float32;
        return true;
    }
    if (wfx->wFormatTag == WAVE_FORMAT_PCM) {
        if (wfx->wBitsPerSample == 16) {
            out_enc = WasapiOutputEncoding::PcmS16Le;
            return true;
        }
        if (wfx->wBitsPerSample == 24) {
            out_enc = WasapiOutputEncoding::PcmS24PackedLe;
            return true;
        }
        if (wfx->wBitsPerSample == 32) {
            out_enc = WasapiOutputEncoding::PcmS32Le;
            return true;
        }
    }
    if (wfx->wFormatTag == WAVE_FORMAT_EXTENSIBLE && wfx->cbSize >= 22) {
        const auto* ext = reinterpret_cast<const WAVEFORMATEXTENSIBLE*>(wfx);
        if (IsEqualGUID(ext->SubFormat, kSubtypeIeeeFloat) && wfx->wBitsPerSample == 32) {
            out_enc = WasapiOutputEncoding::Float32;
            return true;
        }
        if (IsEqualGUID(ext->SubFormat, kSubtypePcm)) {
            if (wfx->wBitsPerSample == 16) {
                out_enc = WasapiOutputEncoding::PcmS16Le;
                return true;
            }
            if (wfx->wBitsPerSample == 24) {
                out_enc = WasapiOutputEncoding::PcmS24PackedLe;
                return true;
            }
            if (wfx->wBitsPerSample == 32) {
                out_enc = (ext->Samples.wValidBitsPerSample == 24)
                              ? WasapiOutputEncoding::PcmS24In32Le
                              : WasapiOutputEncoding::PcmS32Le;
                return true;
            }
        }
    }
    return false;
}

WAVEFORMATEXTENSIBLE BuildRequestedWaveFormat(const AudioStreamConfig& cfg) {
    WAVEFORMATEXTENSIBLE wf{};
    const uint16_t valid_bits = ValidBitsPerSample(cfg.format);
    const uint16_t container_bits = static_cast<uint16_t>(BytesPerSample(cfg.format) * 8u);
    wf.Format.wFormatTag = WAVE_FORMAT_EXTENSIBLE;
    wf.Format.nChannels = cfg.channels;
    wf.Format.nSamplesPerSec = cfg.sample_rate;
    wf.Format.wBitsPerSample = container_bits;
    wf.Format.nBlockAlign = static_cast<WORD>(cfg.channels * (container_bits / 8u));
    wf.Format.nAvgBytesPerSec = cfg.sample_rate * wf.Format.nBlockAlign;
    wf.Format.cbSize = 22;
    wf.Samples.wValidBitsPerSample = valid_bits;
    wf.dwChannelMask = 0x3u;  // SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT
    wf.SubFormat = kSubtypePcm;
    return wf;
}

std::string QueryDeviceFriendlyName(IMMDevice* device) {
    if (!device) {
        return {};
    }
    Microsoft::WRL::ComPtr<IPropertyStore> store;
    if (FAILED(device->OpenPropertyStore(STGM_READ, &store)) || !store) {
        return {};
    }
    PROPVARIANT var;
    PropVariantInit(&var);
    std::string name;
    if (SUCCEEDED(store->GetValue(kPkeyDeviceFriendlyName, &var))) {
        if (var.vt == VT_LPWSTR && var.pwszVal) {
            name = WideToUtf8(var.pwszVal);
        }
        PropVariantClear(&var);
    }
    return name;
}

}  // namespace

WasapiAudioOutput::~WasapiAudioOutput() {
    Stop();
    if (buffer_event_) {
        CloseHandle(buffer_event_);
        buffer_event_ = nullptr;
    }
    if (stop_event_) {
        CloseHandle(stop_event_);
        stop_event_ = nullptr;
    }
}

bool WasapiAudioOutput::Initialize(
    const AudioStreamConfig& config,
    IndependentMediaClock* audio_clock,
    ViewerMetricsCollector* metrics) {
    Stop();

    if (!IsSupportedAudioConfig(config)) {
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = AudioOutputStatus{};
        status_.active_backend = config.backend;
        status_.requested_format = FormatRequestedString(config);
        status_.note = "Unsupported audio config: requires stereo 44.1/48 kHz 16-bit or 24-bit PCM.";
        return false;
    }

    config_ = config;
    audio_clock_ = audio_clock;
    metrics_ = metrics;
    rendered_frames_.store(0, std::memory_order_relaxed);
    first_packet_pts_us_.store(0, std::memory_order_relaxed);
    has_first_packet_pts_.store(false, std::memory_order_relaxed);

    if (!stop_event_) {
        stop_event_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    } else {
        ResetEvent(stop_event_);
    }
    if (!buffer_event_) {
        buffer_event_ = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    } else {
        ResetEvent(buffer_event_);
    }

    if (config.backend == AudioBackendMode::NullPacedCiOnly) {
        output_sample_rate_ = config.sample_rate;
        output_channels_ = config.channels;
        output_encoding_ = WasapiOutputEncoding::Float32;
        use_software_resampler_ = false;
        resampler_.Configure(config.sample_rate, output_sample_rate_);

        const size_t cap_frames = std::max<size_t>(
            1024,
            static_cast<size_t>((static_cast<uint64_t>(output_sample_rate_) * config.ring_buffer_capacity_ms) / 1000u));
        const size_t prebuf_frames =
            static_cast<size_t>((static_cast<uint64_t>(output_sample_rate_) * config.prebuffer_ms) / 1000u);
        ring_.Reset(cap_frames, prebuf_frames);

        {
            std::lock_guard<std::mutex> lock(status_mutex_);
            status_ = AudioOutputStatus{};
            status_.active_backend = AudioBackendMode::NullPacedCiOnly;
            status_.wasapi_initialized = false;
            status_.device_name = "NullPacedCiOnly (non-physical)";
            status_.requested_format = FormatRequestedString(config);
            status_.mix_format = "n/a (null paced sink)";
            status_.note = "Explicit CI/headless paced audio sink; physical WASAPI not tested.";
        }
        initialized_.store(true, std::memory_order_release);
        return true;
    }

    if (!InitializeWasapi(config)) {
        initialized_.store(false, std::memory_order_release);
        return false;
    }

    const size_t cap_frames = std::max<size_t>(
        1024,
        static_cast<size_t>((static_cast<uint64_t>(output_sample_rate_) * config.ring_buffer_capacity_ms) / 1000u));
    const size_t prebuf_frames =
        static_cast<size_t>((static_cast<uint64_t>(output_sample_rate_) * config.prebuffer_ms) / 1000u);
    ring_.Reset(cap_frames, prebuf_frames);
    initialized_.store(true, std::memory_order_release);
    return true;
}

bool WasapiAudioOutput::InitializeWasapi(const AudioStreamConfig& config) {
    device_.Reset();
    audio_client_.Reset();
    render_client_.Reset();
    device_clock_.Reset();
    wasapi_buffer_frames_ = 0;

    AudioOutputStatus st;
    st.active_backend = AudioBackendMode::WasapiSharedEvent;
    st.requested_format = FormatRequestedString(config);

    Microsoft::WRL::ComPtr<IMMDeviceEnumerator> enumerator;
    HRESULT hr = CoCreateInstance(
        __uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, IID_PPV_ARGS(&enumerator));
    if (FAILED(hr) || !enumerator) {
        st.note = "CoCreateInstance(MMDeviceEnumerator) failed: " + HResultHex(hr);
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = st;
        return false;
    }

    hr = enumerator->GetDefaultAudioEndpoint(eRender, eConsole, &device_);
    if (FAILED(hr) || !device_) {
        st.note = "No default WASAPI render endpoint available: " + HResultHex(hr);
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = st;
        return false;
    }

    st.device_name = QueryDeviceFriendlyName(device_.Get());
    if (st.device_name.empty()) {
        st.device_name = "Default Windows Render Endpoint";
    }

    hr = device_->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
                           reinterpret_cast<void**>(audio_client_.GetAddressOf()));
    if (FAILED(hr) || !audio_client_) {
        st.note = "IMMDevice::Activate(IAudioClient) failed: " + HResultHex(hr);
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = st;
        return false;
    }

    WAVEFORMATEX* mix_format = nullptr;
    hr = audio_client_->GetMixFormat(&mix_format);
    if (FAILED(hr) || !mix_format) {
        st.note = "IAudioClient::GetMixFormat failed: " + HResultHex(hr);
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = st;
        return false;
    }
    st.mix_format = DescribeWaveFormat(mix_format);

    // Attempt 1: Shared event-driven with requested 16/24-bit 44.1/48 kHz format via AUTOCONVERTPCM.
    WAVEFORMATEXTENSIBLE requested_wf = BuildRequestedWaveFormat(config);
    const DWORD auto_flags =
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK |
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM |
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

    hr = audio_client_->Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        auto_flags,
        0,  // Use engine default shared buffer duration
        0,  // Periodicity MUST be 0 in shared mode
        reinterpret_cast<const WAVEFORMATEX*>(&requested_wf),
        nullptr);

    if (SUCCEEDED(hr)) {
        output_sample_rate_ = config.sample_rate;
        output_channels_ = config.channels;
        if (config.format == AudioSampleFormat::PcmS16Le) {
            output_encoding_ = WasapiOutputEncoding::PcmS16Le;
        } else if (config.format == AudioSampleFormat::PcmS24Le) {
            output_encoding_ = WasapiOutputEncoding::PcmS24PackedLe;
        } else {
            output_encoding_ = WasapiOutputEncoding::PcmS24In32Le;
        }
        use_software_resampler_ = false;
        st.note = "WASAPI shared/event-driven initialized with direct PCM format (AUTOCONVERTPCM).";
    } else {
        // Attempt 2: Initialize directly with the Windows shared mix format and adapt in software.
        audio_client_.Reset();
        hr = device_->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
                               reinterpret_cast<void**>(audio_client_.GetAddressOf()));
        if (FAILED(hr) || !audio_client_) {
            CoTaskMemFree(mix_format);
            st.note = "Re-activating IAudioClient for mix-format fallback failed: " + HResultHex(hr);
            std::lock_guard<std::mutex> lock(status_mutex_);
            status_ = st;
            return false;
        }

        WasapiOutputEncoding mix_enc = WasapiOutputEncoding::Float32;
        if (!DetectWaveFormatEncoding(mix_format, mix_enc)) {
            CoTaskMemFree(mix_format);
            st.note = "Unsupported WASAPI mix format: " + st.mix_format;
            std::lock_guard<std::mutex> lock(status_mutex_);
            status_ = st;
            return false;
        }

        hr = audio_client_->Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            0,
            0,
            mix_format,
            nullptr);
        if (FAILED(hr)) {
            CoTaskMemFree(mix_format);
            st.note = "IAudioClient::Initialize (mix format fallback) failed: " + HResultHex(hr);
            std::lock_guard<std::mutex> lock(status_mutex_);
            status_ = st;
            return false;
        }

        output_sample_rate_ = mix_format->nSamplesPerSec;
        output_channels_ = mix_format->nChannels;
        output_encoding_ = mix_enc;
        use_software_resampler_ = (output_sample_rate_ != config.sample_rate);
        st.note = use_software_resampler_
                      ? "WASAPI shared/event-driven using mix format with software SRC."
                      : "WASAPI shared/event-driven using mix format.";
    }

    CoTaskMemFree(mix_format);
    mix_format = nullptr;

    resampler_.Configure(config.sample_rate, output_sample_rate_);

    hr = audio_client_->SetEventHandle(buffer_event_);
    if (FAILED(hr)) {
        st.note = "IAudioClient::SetEventHandle failed: " + HResultHex(hr);
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = st;
        return false;
    }

    hr = audio_client_->GetBufferSize(&wasapi_buffer_frames_);
    if (FAILED(hr) || wasapi_buffer_frames_ == 0) {
        st.note = "IAudioClient::GetBufferSize failed: " + HResultHex(hr);
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = st;
        return false;
    }

    hr = audio_client_->GetService(IID_PPV_ARGS(&render_client_));
    if (FAILED(hr) || !render_client_) {
        st.note = "IAudioClient::GetService(IAudioRenderClient) failed: " + HResultHex(hr);
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = st;
        return false;
    }

    // Optional IAudioClock for device-level position telemetry.
    audio_client_->GetService(IID_PPV_ARGS(&device_clock_));

    st.wasapi_initialized = true;
    {
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_ = st;
    }
    return true;
}

bool WasapiAudioOutput::Start() {
    if (!initialized_.load(std::memory_order_acquire)) {
        return false;
    }
    if (running_.exchange(true)) {
        return true;
    }
    ResetEvent(stop_event_);

    if (config_.backend == AudioBackendMode::NullPacedCiOnly) {
        render_thread_ = std::thread(&WasapiAudioOutput::NullPacedThreadMain, this);
        return true;
    }

    // Pre-fill initial buffer with silence so Start() begins cleanly without an immediate glitch.
    BYTE* initial_data = nullptr;
    if (SUCCEEDED(render_client_->GetBuffer(wasapi_buffer_frames_, &initial_data))) {
        render_client_->ReleaseBuffer(wasapi_buffer_frames_, AUDCLNT_BUFFERFLAGS_SILENT);
    }

    HRESULT hr = audio_client_->Start();
    if (FAILED(hr)) {
        running_.store(false);
        std::lock_guard<std::mutex> lock(status_mutex_);
        status_.note = "IAudioClient::Start failed: " + HResultHex(hr);
        return false;
    }

    render_thread_ = std::thread(&WasapiAudioOutput::WasapiThreadMain, this);
    return true;
}

void WasapiAudioOutput::Stop() {
    if (running_.exchange(false)) {
        if (stop_event_) {
            SetEvent(stop_event_);
        }
        if (render_thread_.joinable()) {
            render_thread_.join();
        }
        if (audio_client_) {
            audio_client_->Stop();
        }
    }
}

bool WasapiAudioOutput::SubmitPacket(const AudioPacket& packet) {
    if (!initialized_.load(std::memory_order_acquire)) {
        return false;
    }
    std::lock_guard<std::mutex> lock(producer_mutex_);
    if (!ConvertPcmToFloatStereo(
            packet.pcm_bytes.data(),
            packet.pcm_bytes.size(),
            config_.format,
            packet.frame_count,
            scratch_float_)) {
        return false;
    }

    bool expected = false;
    if (has_first_packet_pts_.compare_exchange_strong(expected, true)) {
        first_packet_pts_us_.store(packet.pts_us, std::memory_order_relaxed);
    } else if (packet.is_discontinuity && audio_clock_) {
        audio_clock_->Reanchor(packet.pts_us, NowMonotonicUs());
    }

    const float* to_write = scratch_float_.data();
    size_t write_frames = packet.frame_count;
    if (use_software_resampler_) {
        resampler_.Process(scratch_float_.data(), packet.frame_count, scratch_resampled_);
        to_write = scratch_resampled_.data();
        write_frames = scratch_resampled_.size() / 2u;
    }

    ring_.WriteFrames(to_write, write_frames);
    return true;
}

void WasapiAudioOutput::SignalEndOfStream() {
    ring_.SignalEndOfStream();
}

AudioOutputStatus WasapiAudioOutput::Status() const {
    std::lock_guard<std::mutex> lock(status_mutex_);
    return status_;
}

void WasapiAudioOutput::WasapiThreadMain() {
    DWORD task_index = 0;
    HANDLE avrt_handle = AvSetMmThreadCharacteristicsW(L"Pro Audio", &task_index);

    std::vector<float> pull_buffer(static_cast<size_t>(wasapi_buffer_frames_) * 2u, 0.0f);
    HANDLE wait_handles[2] = {stop_event_, buffer_event_};
    int64_t prev_callback_us = 0;

    while (running_.load(std::memory_order_acquire)) {
        const DWORD wait_res = WaitForMultipleObjects(2, wait_handles, FALSE, 100);
        if (wait_res == WAIT_OBJECT_0) {
            break;
        }
        if (wait_res != WAIT_OBJECT_0 + 1) {
            continue;
        }

        const int64_t now_us = NowMonotonicUs();
        if (prev_callback_us > 0 && metrics_) {
            metrics_->RecordAudioCallbackIntervalUs(static_cast<double>(now_us - prev_callback_us));
        }
        prev_callback_us = now_us;

        UINT32 padding_frames = 0;
        HRESULT hr = audio_client_->GetCurrentPadding(&padding_frames);
        if (FAILED(hr)) {
            if (hr == AUDCLNT_E_DEVICE_INVALIDATED) {
                std::lock_guard<std::mutex> lock(status_mutex_);
                status_.note = "WASAPI endpoint invalidated during playback.";
                break;
            }
            continue;
        }

        if (padding_frames >= wasapi_buffer_frames_) {
            continue;
        }
        const UINT32 frames_available = wasapi_buffer_frames_ - padding_frames;
        if (pull_buffer.size() < static_cast<size_t>(frames_available) * 2u) {
            pull_buffer.resize(static_cast<size_t>(frames_available) * 2u);
        }

        BYTE* dst = nullptr;
        hr = render_client_->GetBuffer(frames_available, &dst);
        if (FAILED(hr) || !dst) {
            continue;
        }

        bool underrun = false;
        const size_t real_frames = ring_.ReadFrames(pull_buffer.data(), frames_available, &underrun);
        DWORD release_flags = 0;
        if (real_frames == 0) {
            release_flags = AUDCLNT_BUFFERFLAGS_SILENT;
        } else {
            ConvertFloatStereoToOutput(
                pull_buffer.data(), frames_available, output_encoding_, output_channels_, dst);
        }

        render_client_->ReleaseBuffer(frames_available, release_flags);

        if (real_frames > 0) {
            const uint64_t total_rendered =
                rendered_frames_.fetch_add(real_frames, std::memory_order_relaxed) + real_frames;
            if (audio_clock_) {
                const int64_t base_pts = first_packet_pts_us_.load(std::memory_order_relaxed);
                const int64_t audio_pts_us =
                    base_pts + static_cast<int64_t>((total_rendered * 1000000ULL) / output_sample_rate_);
                audio_clock_->MarkPresented(audio_pts_us, now_us);
            }
        }
    }

    if (avrt_handle) {
        AvRevertMmThreadCharacteristics(avrt_handle);
    }
}

void WasapiAudioOutput::NullPacedThreadMain() {
    // Deterministic 10 ms period pacing for headless CI smoke tests (explicitly marked non-physical).
    const uint32_t period_frames = output_sample_rate_ / 100u;  // 480 @ 48kHz, 441 @ 44.1kHz
    std::vector<float> pull_buffer(static_cast<size_t>(period_frames) * 2u, 0.0f);

    int64_t next_tick_us = NowMonotonicUs();
    int64_t prev_tick_us = 0;

    while (running_.load(std::memory_order_acquire)) {
        next_tick_us += 10000;  // 10 ms
        const int64_t now_before_sleep = NowMonotonicUs();
        const int64_t wait_us = next_tick_us - now_before_sleep;
        if (wait_us > 1000) {
            const DWORD wait_ms = static_cast<DWORD>(wait_us / 1000);
            if (WaitForSingleObject(stop_event_, wait_ms) == WAIT_OBJECT_0) {
                break;
            }
        } else if (WaitForSingleObject(stop_event_, 0) == WAIT_OBJECT_0) {
            break;
        }

        const int64_t now_us = NowMonotonicUs();
        if (prev_tick_us > 0 && metrics_) {
            metrics_->RecordAudioCallbackIntervalUs(static_cast<double>(now_us - prev_tick_us));
        }
        prev_tick_us = now_us;

        bool underrun = false;
        const size_t real_frames = ring_.ReadFrames(pull_buffer.data(), period_frames, &underrun);
        if (real_frames > 0) {
            const uint64_t total_rendered =
                rendered_frames_.fetch_add(real_frames, std::memory_order_relaxed) + real_frames;
            if (audio_clock_) {
                const int64_t base_pts = first_packet_pts_us_.load(std::memory_order_relaxed);
                const int64_t audio_pts_us =
                    base_pts + static_cast<int64_t>((total_rendered * 1000000ULL) / output_sample_rate_);
                audio_clock_->MarkPresented(audio_pts_us, now_us);
            }
        }
    }
}

}  // namespace tailremote::viewer
