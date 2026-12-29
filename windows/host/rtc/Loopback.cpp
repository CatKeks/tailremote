#include "Loopback.h"
#include "media/MediaClock.h"
#include "media/Desktop.h"
#include "media_clock.h"
#include <audioclient.h>
#include <avrt.h>
#include <mmdeviceapi.h>
#include <functiondiscoverykeys_devpkey.h>
#include <propvarutil.h>
#include "TailOpus.h"
#include "pcm_capture.h"
#include "pcm_idle_pacer.h"
#include "tailrtc.h"
#include <atomic>
#include <cstdio>
#include <new>
#include <array>
#include <algorithm>

namespace tv {
namespace {
std::wstring endpointId(IMMDevice* device);
std::wstring endpointName(IMMDevice* device);
HRESULT resolveRenderDevice(IMMDeviceEnumerator* e,const AudioRenderSelection& selection,IMMDevice** out);
bool activeEndpoint(IMMDevice* device);

AudioRenderSelectionModel& outputSelectionModel(){static AudioRenderSelectionModel model;return model;}

class MmcssGuard final {
public:
    MmcssGuard() {
        DWORD taskIndex = 0;
        handle_ = AvSetMmThreadCharacteristicsW(L"Pro Audio", &taskIndex);
        if (!handle_) handle_ = AvSetMmThreadCharacteristicsW(L"Audio", &taskIndex);
    }
    ~MmcssGuard() {
        if (handle_) AvRevertMmThreadCharacteristics(handle_);
    }
    MmcssGuard(const MmcssGuard&) = delete;
    MmcssGuard& operator=(const MmcssGuard&) = delete;

private:
    HANDLE handle_ = nullptr;
};

class DefaultRenderWatcher final : public IMMNotificationClient {
public:
    explicit DefaultRenderWatcher(std::wstring target={}) : target_(std::move(target)) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == __uuidof(IMMNotificationClient)) {
            *ppv = static_cast<IMMNotificationClient*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return refs_.fetch_add(1, std::memory_order_relaxed) + 1;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG n = refs_.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (n == 0) delete this;
        return n;
    }

    HRESULT STDMETHODCALLTYPE OnDeviceStateChanged(LPCWSTR id, DWORD state) override {
        if(id && !target_.empty() && target_==id && state!=DEVICE_STATE_ACTIVE)
            changed_.store(true,std::memory_order_release);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnDeviceAdded(LPCWSTR) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnDeviceRemoved(LPCWSTR id) override {
        if(id && !target_.empty() && target_==id)
            changed_.store(true,std::memory_order_release);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnPropertyValueChanged(LPCWSTR, const PROPERTYKEY) override { return S_OK; }

    HRESULT STDMETHODCALLTYPE OnDefaultDeviceChanged(EDataFlow flow, ERole role, LPCWSTR) override {
        if (target_.empty() && flow == eRender && role == eConsole) {
            changed_.store(true, std::memory_order_release);
        }
        return S_OK;
    }

    bool changed() const { return changed_.load(std::memory_order_acquire); }
    void consumeChange() { changed_.exchange(false, std::memory_order_acq_rel); }

private:
    const std::wstring target_;
    std::atomic<ULONG> refs_{1};
    std::atomic_bool changed_{false};
};
} // namespace

bool Loopback::start(PacketCallback onPacket, AudioRenderSelection selection, FailureCallback failure) {
    if (!audioRenderSelectionCurrent(selection)) return false;
    if (running_.load(std::memory_order_relaxed)) return true;
    lastSignalNs_.store(0,std::memory_order_release);
    HANDLE readyEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!readyEvent) return false;
    struct EventGuard {
        HANDLE h;
        ~EventGuard() { if (h) CloseHandle(h); }
    } eventGuard{readyEvent};
    bool readyOk = false;
    thread_ = std::jthread([this, onPacket = std::move(onPacket), selection=std::move(selection),
                            failure=std::move(failure), readyEvent, &readyOk](std::stop_token stop) mutable {
        MmcssGuard mmcss;
        auto init = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        bool signaled = false, explicitFailed = false;
        const bool fixed=selection.explicitSelection();
        auto permitted=[&]{return !stop.stop_requested()&&audioRenderSelectionCurrent(selection);};
        auto signalReady = [&](bool ok) {
            if (!signaled) {
                readyOk = ok;
                signaled = true;
                SetEvent(readyEvent);
            }
        };
        auto checkAudio = [&](HRESULT hr, const char* op) -> bool {
            if (SUCCEEDED(hr)) return true;
            std::fprintf(stderr, "WASAPI: %s\n", formatHr(hr, op).c_str());
            return false;
        };
        TailOpusEncoder* encoder = tailopus_create(48000, 2, 128000);
        if (!encoder) {
            std::fprintf(stderr, "WASAPI: Opus CELT encoder initialization failed\n");
        } else {
            WAVEFORMATEX fmt{WAVE_FORMAT_PCM, 2, 48000, 192000, 4, 16, 0};
            constexpr size_t kFrameSamples = 960; // 20 ms at 48 kHz
            constexpr size_t kFrameInts = kFrameSamples * 2; // stereo
            std::array<int16_t, kFrameInts> pending{};
            size_t accumFrames = 0;
            uint8_t opusBuf[TAILRTC_AUDIO_MAX_PAYLOAD];
            tr_media_audio_rtp_clock_t rtpClock{};
            uint64_t expectedPosition = 0;
            bool hasPosition = false;

            running_.store(true, std::memory_order_release);

            {
                ComPtr<IMMDeviceEnumerator> endpoints;
                ComPtr<DefaultRenderWatcher> watcher;
                bool watcherRegistered = false;
                auto resetMonitor = [&]() {
                    if (watcherRegistered && endpoints && watcher) {
                        endpoints->UnregisterEndpointNotificationCallback(watcher.Get());
                        watcherRegistered = false;
                    }
                    watcher.Reset();
                    endpoints.Reset();
                };
                struct MonitorGuard {
                    decltype(resetMonitor)& reset;
                    ~MonitorGuard() { reset(); }
                } monitorGuard{resetMonitor};

                while (permitted()) {
                    bool switched = false;
                    HRESULT lastHr = S_OK;
                    auto trackAudio = [&](HRESULT hr, const char* op) -> bool {
                        lastHr = hr;
                        return checkAudio(hr, op);
                    };

                    if (!endpoints) {
                        if (trackAudio(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, IID_PPV_ARGS(&endpoints)), "Audio endpoints")) {
                            watcher.Attach(new (std::nothrow) DefaultRenderWatcher(selection.id));
                            if (watcher && checkAudio(endpoints->RegisterEndpointNotificationCallback(watcher.Get()), "Register audio device watcher")) {
                                watcherRegistered = true;
                            }
                        }
                    }

                    if (endpoints) {
                        ComPtr<IMMDevice> speaker;
                        ComPtr<IAudioClient> audio;
                        ComPtr<IAudioCaptureClient> capture;

                        if (watcher) watcher->consumeChange();
                        if (trackAudio(resolveRenderDevice(endpoints.Get(),selection,speaker.GetAddressOf()), "Audio render endpoint") &&
                            trackAudio(speaker->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, (void**)audio.GetAddressOf()), "Activate loopback") &&
                            trackAudio(audio->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK |
                                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                                200000, 0, &fmt, nullptr), "Initialize system audio") &&
                            trackAudio(audio->GetService(IID_PPV_ARGS(&capture)), "Loopback capture service") &&
                            permitted() && trackAudio(audio->Start(), "Start system audio")) {
                            signalReady(true);
                            lastSignalNs_.store(0,std::memory_order_release);
                            accumFrames = 0;
                            rtpClock.anchored = 0;
                            hasPosition = false;

                            ULONGLONG lastCheck=0;
                            while (permitted()) {
                                const auto now=GetTickCount64();
                                if(fixed && now-lastCheck>=500u){
                                    lastCheck=now;
                                    if(!activeEndpoint(speaker.Get()))break;
                                }
                                if (watcher && watcher->changed()) {
                                    switched = true;
                                    break;
                                }
                                UINT32 size = 0;
                                if (!trackAudio(capture->GetNextPacketSize(&size), "Read audio endpoint")) break;
                                if (!size) { Sleep(3); continue; }
                                BYTE* data = nullptr;
                                DWORD flags = 0;
                                UINT64 position = 0, qpc100ns = 0;
                                if (!trackAudio(capture->GetBuffer(&data, &size, &flags, &position, &qpc100ns), "Read system audio")) break;
                                const bool hasValidTs = !(flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR) && qpc100ns > 0;
                                const uint64_t posDiff = hasPosition
                                    ? (position >= expectedPosition ? position - expectedPosition : expectedPosition - position)
                                    : 0ULL;
                                const bool discontinuity =
                                    (flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY) != 0 ||
                                    posDiff > TR_AUDIO_MAX_DRIFT_SAMPLES;
                                const uint32_t bufferTs = mediaRtpTimestamp(
                                    hasValidTs ? qpc100ns * 100ULL : mediaNowNs(), 48000);
                                if (tr_media_audio_rtp_sync(&rtpClock, bufferTs, hasValidTs ? 1 : 0,
                                                            static_cast<uint32_t>(accumFrames),
                                                            static_cast<uint32_t>(kFrameSamples),
                                                            discontinuity ? 1 : 0)) {
                                    accumFrames = 0;
                                }
                                size_t offset = 0;
                                while (offset < size && permitted()) {
                                    const size_t take = std::min(kFrameSamples - accumFrames, size_t(size) - offset);
                                    auto* dst = pending.data() + accumFrames * 2;
                                    if (flags & AUDCLNT_BUFFERFLAGS_SILENT) {
                                        std::fill_n(dst, take * 2, int16_t{0});
                                    } else {
                                        std::copy_n(reinterpret_cast<const int16_t*>(data) + offset * 2, take * 2, dst);
                                        if(std::any_of(dst,dst+take*2u,[](int16_t sample){return sample!=0;}))
                                            lastSignalNs_.store(mediaNowNs(),std::memory_order_release);
                                    }
                                    accumFrames += take;
                                    offset += take;
                                    if (accumFrames == kFrameSamples) {
                                        const uint32_t packetTs = tr_media_audio_rtp_commit(
                                            &rtpClock, static_cast<uint32_t>(kFrameSamples));
                                        int encoded = tailopus_encode_i16(encoder, pending.data(), int(kFrameSamples),
                                                                          opusBuf, int(sizeof(opusBuf)));
                                        if (encoded > 0 && onPacket && permitted()) {
                                            onPacket(opusBuf, static_cast<size_t>(encoded), packetTs);
                                        }
                                        accumFrames = 0;
                                    }
                                }
                                expectedPosition = position + size;
                                hasPosition = true;
                                capture->ReleaseBuffer(size);
                            }
                            audio->Stop();
                            accumFrames = 0;
                        } else {
                            signalReady(!fixed);
                        }
                    } else {
                        signalReady(!fixed);
                    }

                    // An explicit choice never reopens a different device, or
                    // resumes on hotplug without a fresh session. Default mode
                    // retains the existing OS-default switching/retry behavior.
                    if(fixed){explicitFailed=permitted();break;}

                    if (lastHr == AUDCLNT_E_SERVICE_NOT_RUNNING || HRESULT_FACILITY(lastHr) == FACILITY_RPC) {
                        resetMonitor();
                    }

                    if (switched) continue;
                    for (int i = 0; i < 10 && permitted(); ++i) {
                        if (i >= 1 && watcher && watcher->changed()) break;
                        Sleep(50);
                    }
                }
            }
        }
        signalReady(false);
        if (encoder) tailopus_destroy(encoder);
        if (SUCCEEDED(init)) CoUninitialize();
        // Latch explicit endpoint failure before publishing not-running, so a
        // concurrent old-session audio reconfigure cannot silently reopen it.
        if(fixed && (explicitFailed||!encoder) && permitted() && failure)failure();
        running_.store(false, std::memory_order_release);
    });
    WaitForSingleObject(readyEvent, INFINITE);
    return readyOk;
}

void Loopback::stop() {
    if (thread_.joinable()) {
        thread_.request_stop();
        thread_.join();
    }
    running_.store(false, std::memory_order_release);
}

bool StudioLoopback::start(StudioPCMProfile profile, PacketCallback emit,
                           KeepRunning keepRunning, FailureCallback failure, AudioRenderSelection selection,SiblingSignal siblingSignal) {
    if (!audioRenderSelectionCurrent(selection)) return false;
    if (running_.load(std::memory_order_acquire)) return true;
    if (!selectStudioPCM(true, true, profile.version, profile.rate, profile.bits,profile.frames) || !emit || !keepRunning) return false;
    sourceFrames_.store(0,std::memory_order_release);sourceSilentFrames_.store(0,std::memory_order_release);
    idleGeneratedFrames_.store(0,std::memory_order_release);sourceBuffers_.store(0,std::memory_order_release);
    sourceDiscontinuities_.store(0,std::memory_order_release);sourceIdle_.store(false,std::memory_order_release);
    sourceFailure_.store("",std::memory_order_release);
    HANDLE readyEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!readyEvent) {sourceFailure_.store("capture-init-failed",std::memory_order_release); return false;}
    struct EventGuard { HANDLE h; ~EventGuard() { if (h) CloseHandle(h); } } eventGuard{readyEvent};
    bool readyOk = false;
    thread_ = std::jthread([this, profile, emit=std::move(emit), keepRunning=std::move(keepRunning),
                            failure=std::move(failure), selection=std::move(selection), siblingSignal=std::move(siblingSignal), readyEvent, &readyOk](std::stop_token stop) mutable {
        MmcssGuard mmcss;
        HRESULT co = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        bool opened = false;
        bool unexpected = false;
        auto failSource=[&](const char* reason) {
            sourceFailure_.store(reason,std::memory_order_release);
            unexpected=true;
        };
        auto signal = [&](bool ok) {
            readyOk = ok;
            SetEvent(readyEvent);
        };
        auto permitted = [&] { return !stop.stop_requested() && audioRenderSelectionCurrent(selection) && keepRunning(); };
        if (SUCCEEDED(co) && permitted()) {
            ComPtr<IMMDeviceEnumerator> enumerator;
            ComPtr<IMMDevice> speaker;
            ComPtr<IAudioClient> audio;
            ComPtr<IAudioCaptureClient> capture;
            ComPtr<DefaultRenderWatcher> watcher;
            bool registered=false;
            auto unregister=[&]{if(registered&&enumerator&&watcher)enumerator->UnregisterEndpointNotificationCallback(watcher.Get());};
            struct MonitorGuard {decltype(unregister)& fn;~MonitorGuard(){fn();}} monitor{unregister};
            const bool endpointsReady=SUCCEEDED(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,IID_PPV_ARGS(&enumerator)));
            if(endpointsReady){
                watcher.Attach(new (std::nothrow) DefaultRenderWatcher(selection.id));
                registered=watcher&&SUCCEEDED(enumerator->RegisterEndpointNotificationCallback(watcher.Get()));
            }
            // True float source before the old S16/Opus pipeline. Shared-mode
            // endpoint conversion may resample; never claim native DAC bit-perfectness.
            WAVEFORMATEX fmt{WAVE_FORMAT_IEEE_FLOAT, 2, profile.rate, profile.rate * 8u, 8, 32, 0};
            tr_pcm_capture packetizer{};
            tr_pcm_format wire{profile.rate,profile.bits};
            tr_pcm_position first{0u,0u};
            auto emitBridge = [](void* ctx, const uint8_t* packet, size_t len) -> int {
                return (*static_cast<PacketCallback*>(ctx))(packet,len) ? 1 : 0;
            };
            if (tr_pcm_capture_init_version(&packetizer, wire,profile.version,profile.frames, first, emitBridge, &emit) &&
                endpointsReady &&
                SUCCEEDED(resolveRenderDevice(enumerator.Get(),selection,speaker.GetAddressOf())) &&
                SUCCEEDED(speaker->Activate(__uuidof(IAudioClient),CLSCTX_ALL,nullptr,(void**)audio.GetAddressOf())) &&
                SUCCEEDED(audio->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK |
                                             AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                                             200000,0,&fmt,nullptr)) &&
                SUCCEEDED(audio->GetService(IID_PPV_ARGS(&capture))) &&
                permitted() && SUCCEEDED(audio->Start())) {
                opened = true;
                running_.store(true,std::memory_order_release);
                signal(true);
                // Size-zero polls are normal between device periods. Use the
                // actual device period/buffer when available before declaring
                // idle; no timestamp extrapolation through genuine failures.
                uint64_t graceNs=StudioIdlePacer::kIdleGraceNs;
                REFERENCE_TIME devicePeriod=0;
                UINT32 deviceBufferFrames=0;
                uint64_t periodNs=0,bufferNs=0;
                if(SUCCEEDED(audio->GetDevicePeriod(&devicePeriod,nullptr))&&devicePeriod>0)
                    periodNs=static_cast<uint64_t>(devicePeriod)*100ull;
                if(SUCCEEDED(audio->GetBufferSize(&deviceBufferFrames)))
                    bufferNs=static_cast<uint64_t>(deviceBufferFrames)*StudioIdlePacer::kNs/profile.rate;
                graceNs=std::max(graceNs,bufferNs+periodNs*2u);
                StudioIdlePacer idlePacer(profile.rate,mediaNowNs(),graceNs);
                uint64_t nextFrame = 0u;
                std::array<float, 2048u> zeros{};
                ULONGLONG lastCheck=0;
                while (permitted()) {
                    if(watcher&&watcher->changed()){failSource("capture-endpoint-changed");break;}
                    const auto now=GetTickCount64();
                    if(now-lastCheck>=500u){
                        lastCheck=now;
                        if(!activeEndpoint(speaker.Get())){failSource("capture-endpoint-unavailable");break;}
                    }
                    UINT32 size = 0;
                    if (FAILED(capture->GetNextPacketSize(&size))) { failSource("capture-device-error"); break; }
                    if (!size) {
                        const auto nowNs=mediaNowNs();
                        const auto due=idlePacer.empty(nowNs,siblingSignal&&siblingSignal(nowNs));
                        sourceIdle_.store(idlePacer.idle(),std::memory_order_release);
                        if(due.fault!=StudioIdlePacer::Fault::None){
                            failSource(due.fault==StudioIdlePacer::Fault::SourceMismatch?"capture-source-mismatch":"idle-clock-stalled");break;
                        }
                        if(due.frames){
                            if(!permitted())break;
                            if(due.frames>zeros.size()/2u||
                               tr_pcm_capture_push(&packetizer,TR_PCM_CAPTURE_FLOAT32,zeros.data(),due.frames,
                                                   profile.rate,nextFrame)!=TR_PCM_CAPTURE_OK) {
                                failSource("idle-clock-stalled");break;
                            }
                            nextFrame+=due.frames;idleGeneratedFrames_.fetch_add(due.frames,std::memory_order_release);
                        }
                        Sleep(3);continue;
                    }
                    BYTE* data = nullptr;
                    DWORD flags = 0;
                    UINT64 position = 0, qpc = 0;
                    if (FAILED(capture->GetBuffer(&data,&size,&flags,&position,&qpc))) { failSource("capture-device-error");break; }
                    if(!size){
                        if(FAILED(capture->ReleaseBuffer(0))){failSource("capture-device-error");break;}
                        Sleep(3);continue;
                    }
                    sourceBuffers_.fetch_add(1,std::memory_order_release);
                    const bool discontinuity=(flags&AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY)!=0;
                    if(discontinuity)sourceDiscontinuities_.fetch_add(1,std::memory_order_release);
                    // Only the first actual native buffer may carry the
                    // normal startup discontinuity. Later flagged loss is
                    // ambiguous even after guessed idle: never silently heal.
                    const auto fault=idlePacer.noteDevice(mediaNowNs(),discontinuity);
                    sourceIdle_.store(false,std::memory_order_release);
                    bool ok=fault==StudioIdlePacer::Fault::None;
                    if(!ok)failSource(fault==StudioIdlePacer::Fault::Discontinuity?"capture-discontinuity":"idle-clock-stalled");
                    size_t offset = 0;
                    while (ok && offset < size && permitted()) {
                        const size_t take = std::min<size_t>(1024u,size-offset);
                        const float* source = (flags & AUDCLNT_BUFFERFLAGS_SILENT)
                            ? zeros.data() : (data ? reinterpret_cast<const float*>(data) + offset*2u : nullptr);
                        ok = source && tr_pcm_capture_push(&packetizer,TR_PCM_CAPTURE_FLOAT32,source,take,
                                                             profile.rate,nextFrame) == TR_PCM_CAPTURE_OK;
                        if (ok) {
                            offset+=take; nextFrame+=take;
                            sourceFrames_.fetch_add(take,std::memory_order_release);
                            if(flags&AUDCLNT_BUFFERFLAGS_SILENT)sourceSilentFrames_.fetch_add(take,std::memory_order_release);
                        }else failSource("capture-invalid-samples");
                    }
                    if (FAILED(capture->ReleaseBuffer(size))) {ok=false;failSource("capture-device-error");}
                    if (!ok) break;
                }
                audio->Stop();
            }
        }
        if (!opened) {
            if(permitted())sourceFailure_.store("capture-init-failed",std::memory_order_release);
            signal(false);
        }
        running_.store(false,std::memory_order_release);
        if (SUCCEEDED(co)) CoUninitialize();
        if (opened && unexpected && permitted() && failure) failure();
    });
    WaitForSingleObject(readyEvent,INFINITE);
    return readyOk;
}

void StudioLoopback::stop() {
    if (thread_.joinable()) {
        thread_.request_stop();
        thread_.join();
    }
    running_.store(false,std::memory_order_release);
}

namespace {
std::wstring micEnvironment(const wchar_t* name) {
    DWORD n=GetEnvironmentVariableW(name,nullptr,0);
    if(n==0||n>4096u)return {};
    std::wstring value(n,L'\0');
    DWORD got=GetEnvironmentVariableW(name,value.data(),n);
    if(!got||got>=n)return {};
    value.resize(got);
    return value;
}
std::wstring endpointId(IMMDevice* endpoint) {
    LPWSTR id=nullptr;
    if(!endpoint||FAILED(endpoint->GetId(&id))||!id)return {};
    std::wstring out(id);CoTaskMemFree(id);return out;
}
std::wstring endpointName(IMMDevice* endpoint) {
    ComPtr<IPropertyStore> store;
    if(!endpoint||FAILED(endpoint->OpenPropertyStore(STGM_READ,&store)))return {};
    PROPVARIANT value;PropVariantInit(&value);
    std::wstring out;
    if(SUCCEEDED(store->GetValue(PKEY_Device_FriendlyName,&value))&&value.vt==VT_LPWSTR&&value.pwszVal)
        out=value.pwszVal;
    PropVariantClear(&value);
    return out;
}
std::wstring defaultEndpointId(IMMDeviceEnumerator* e,EDataFlow flow) {
    ComPtr<IMMDevice> d;
    if(!e||FAILED(e->GetDefaultAudioEndpoint(flow,eConsole,&d)))return {};
    return endpointId(d.Get());
}
std::wstring defaultRenderId(IMMDeviceEnumerator* e) {
    return defaultEndpointId(e,eRender);
}
bool activeEndpoint(IMMDevice* device){
    DWORD state=0;
    return device&&SUCCEEDED(device->GetState(&state))&&state==DEVICE_STATE_ACTIVE;
}
HRESULT resolveRenderDevice(IMMDeviceEnumerator* e,const AudioRenderSelection& selection,IMMDevice** out){
    if(!e||!out)return E_POINTER;
    *out=nullptr;
    if(!selection.explicitSelection())return e->GetDefaultAudioEndpoint(eRender,eConsole,out);
    ComPtr<IMMDevice> device;
    auto hr=e->GetDevice(selection.id.c_str(),&device);
    if(FAILED(hr))return hr;
    // Confirm an active render endpoint and the locally validated identity;
    // never fall back to another device if the explicit choice is missing.
    ComPtr<IMMEndpoint> endpoint;
    EDataFlow flow=eAll;
    if(!device||!activeEndpoint(device.Get())||FAILED(device.As(&endpoint))||
       FAILED(endpoint->GetDataFlow(&flow))||flow!=eRender||
       endpointId(device.Get())!=selection.id||endpointName(device.Get())!=selection.name)
        return HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    *out=device.Detach();
    return S_OK;
}
std::vector<AudioRenderEndpoint> enumerateEndpoints(EDataFlow flow){
    std::vector<AudioRenderEndpoint> result;
    HRESULT co=CoInitializeEx(nullptr,COINIT_MULTITHREADED);
    if(FAILED(co)&&co!=RPC_E_CHANGED_MODE)return result;
    {
        ComPtr<IMMDeviceEnumerator> e;
        ComPtr<IMMDeviceCollection> collection;
        if(SUCCEEDED(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,IID_PPV_ARGS(&e)))&&
           SUCCEEDED(e->EnumAudioEndpoints(flow,DEVICE_STATE_ACTIVE,&collection))) {
            const auto current=defaultEndpointId(e.Get(),flow);
            UINT count=0;
            if(SUCCEEDED(collection->GetCount(&count)))for(UINT i=0;i<count;++i) {
                ComPtr<IMMDevice> device;
                if(FAILED(collection->Item(i,&device))||!activeEndpoint(device.Get()))continue;
                auto id=endpointId(device.Get()),name=endpointName(device.Get());
                if(!id.empty()&&!name.empty()) result.push_back({id,name,id==current});
            }
        }
    }
    if(SUCCEEDED(co))CoUninitialize();
    return result;
}
}

std::vector<AudioRenderEndpoint> audioRenderEndpoints(){return enumerateEndpoints(eRender);}
std::vector<AudioCaptureEndpoint> audioCaptureEndpoints(){return enumerateEndpoints(eCapture);}
AudioRenderSelection audioRenderSelection(){return outputSelectionModel().snapshot();}
bool audioRenderSelectionCurrent(const AudioRenderSelection& selection){return outputSelectionModel().current(selection);}
bool setAudioRenderSelection(const std::wstring& id){
    return outputSelectionModel().select(id,id.empty()?std::vector<AudioRenderEndpoint>{}:audioRenderEndpoints());
}

std::optional<StudioMicSelection> studioMicHostSelection() {
    if(micEnvironment(L"TAILREMOTE_STUDIO_MIC_IN")!=L"1")return std::nullopt;
    StudioMicSelection selection{micEnvironment(L"TAILREMOTE_STUDIO_MIC_RENDER_ID"),
                                 micEnvironment(L"TAILREMOTE_STUDIO_MIC_RENDER_NAME")};
    if(selection.id.empty()||selection.name.empty()||audioRenderSelection().id==selection.id)return std::nullopt;
    return selection;
}

std::vector<StudioRenderEndpoint> studioMicRenderEndpoints(){return audioRenderEndpoints();}

void StudioMicRenderer::submit(uint32_t seq,uint64_t frame,const int32_t* samples,size_t count) {
    if(running_.load(std::memory_order_acquire))
        (void)buffer_.push(seq,frame,samples,count,mediaNowNs()/1000u);
}

bool StudioMicRenderer::start(StudioMicSelection selection,KeepRunning keepRunning,FailureCallback failure) {
    if(running_.load(std::memory_order_acquire))return true;
    if(selection.id.empty()||selection.name.empty()||!keepRunning)return false;
    HANDLE readyEvent=CreateEventW(nullptr,TRUE,FALSE,nullptr);
    if(!readyEvent)return false;
    struct EventGuard {HANDLE h;~EventGuard(){if(h)CloseHandle(h);}} guard{readyEvent};
    bool readyOk=false;
    thread_=std::jthread([this,selection=std::move(selection),keepRunning=std::move(keepRunning),
                          failure=std::move(failure),readyEvent,&readyOk](std::stop_token stop) mutable {
        MmcssGuard mmcss;
        HRESULT co=CoInitializeEx(nullptr,COINIT_MULTITHREADED);
        bool opened=false,unexpected=false;
        auto allowed=[&]{return !stop.stop_requested()&&keepRunning();};
        auto signal=[&](bool ok){readyOk=ok;SetEvent(readyEvent);};
        if(SUCCEEDED(co)&&allowed()) {
            {
                ComPtr<IMMDeviceEnumerator> e;
                ComPtr<IMMDevice> device;
                ComPtr<IAudioClient> audio;
                ComPtr<IAudioRenderClient> render;
                ComPtr<DefaultRenderWatcher> watcher;
                bool registered=false;
                auto unregister=[&]{if(registered&&e&&watcher)e->UnregisterEndpointNotificationCallback(watcher.Get());};
                struct MonitorGuard {decltype(unregister)& fn;~MonitorGuard(){fn();}} monitor{unregister};
                WAVEFORMATEX fmt{WAVE_FORMAT_IEEE_FLOAT,2,48000,384000,8,32,0};
                if(SUCCEEDED(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,IID_PPV_ARGS(&e)))&&
                   SUCCEEDED(e->GetDevice(selection.id.c_str(),&device))&&
                   endpointName(device.Get())==selection.name) {
                    watcher.Attach(new (std::nothrow) DefaultRenderWatcher());
                    registered=watcher&&SUCCEEDED(e->RegisterEndpointNotificationCallback(watcher.Get()));
                    auto current=defaultRenderId(e.Get());
                    // Reject default/unknown destination and require default-change notifications.
                    if(registered&&!current.empty()&&current!=selection.id&&
                       SUCCEEDED(device->Activate(__uuidof(IAudioClient),CLSCTX_ALL,nullptr,(void**)audio.GetAddressOf()))&&
                       SUCCEEDED(audio->Initialize(AUDCLNT_SHAREMODE_SHARED,AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM |
                                                  AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,200000,0,&fmt,nullptr))&&
                       SUCCEEDED(audio->GetService(IID_PPV_ARGS(&render)))) {
                        UINT32 maxFrames=0;
                        if(SUCCEEDED(audio->GetBufferSize(&maxFrames))&&maxFrames>0u) {
                            UINT32 target=std::min<UINT32>(maxFrames,480u); BYTE* data=nullptr;
                            if(SUCCEEDED(render->GetBuffer(target,&data))&&
                               SUCCEEDED(render->ReleaseBuffer(target,AUDCLNT_BUFFERFLAGS_SILENT))&&
                               allowed()&&SUCCEEDED(audio->Start())) {
                                opened=true;running_.store(true,std::memory_order_release);signal(true);
                                ULONGLONG lastDefaultCheck=0;
                                while(allowed()) {
                                    // A default endpoint switch invalidates the exclusive
                                    // virtual route; stop rather than risk monitor feedback.
                                    if(watcher->changed()){unexpected=true;break;}
                                    auto now=GetTickCount64();
                                    if(now-lastDefaultCheck>=500u) {
                                        auto currentDefault=defaultRenderId(e.Get());
                                        if(currentDefault.empty()||currentDefault==selection.id){unexpected=true;break;}
                                        lastDefaultCheck=now;
                                    }
                                    UINT32 padding=0;
                                    if(FAILED(audio->GetCurrentPadding(&padding))){unexpected=true;break;}
                                    if(padding<target) {
                                        UINT32 n=target-padding; BYTE* dst=nullptr;
                                        if(FAILED(render->GetBuffer(n,&dst))){unexpected=true;break;}
                                        if(dst) buffer_.render(reinterpret_cast<float*>(dst),n,mediaNowNs()/1000u);
                                        if(FAILED(render->ReleaseBuffer(n,dst?0:AUDCLNT_BUFFERFLAGS_SILENT))){unexpected=true;break;}
                                    }
                                    Sleep(2);
                                }
                                audio->Stop();
                            }
                        }
                    }
                }
            }
            CoUninitialize();
        } else if(SUCCEEDED(co)) CoUninitialize();
        if(!opened)signal(false);
        running_.store(false,std::memory_order_release);
        if(opened&&unexpected&&allowed()&&failure)failure();
    });
    WaitForSingleObject(readyEvent,INFINITE);
    return readyOk;
}

void StudioMicRenderer::stop() {
    if(thread_.joinable()){thread_.request_stop();thread_.join();}
    running_.store(false,std::memory_order_release);
}
} // namespace tv
