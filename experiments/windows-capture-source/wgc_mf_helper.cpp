#include "wgc_owned_window.h"
#include <array>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cmath>
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <mftransform.h>
#include <wmcodecdsp.h>
#include <codecapi.h>
#include <wrl/client.h>
#include <algorithm>
#include <io.h>
#include <fcntl.h>
#include <cstring>
#include <vector>
#include <utility>

using namespace std::chrono_literals;
namespace cap = studio::capture;
namespace wgc = studio::wgc;

namespace {
constexpr uint32_t width = 320, height = 240;
constexpr uint64_t targetToken = 0x501u, decoyToken = 0x502u;
using Pattern = std::array<COLORREF, 4>;
constexpr Pattern first{RGB(240,25,40), RGB(22,220,40), RGB(35,45,230), RGB(238,220,30)};
constexpr Pattern second{RGB(20,215,220), RGB(230,25,220), RGB(225,225,225), RGB(230,105,20)};
constexpr Pattern decoy{RGB(190,20,110), RGB(190,20,110), RGB(190,20,110), RGB(190,20,110)};

[[noreturn]] void fail(const char* message) {
    std::fprintf(stderr, "[FAIL] %s\n", message);
    std::exit(1);
}
#define CHECK(condition) do { if (!(condition)) fail(#condition); } while (false)

LRESULT CALLBACK paintWindow(HWND hwnd, UINT message, WPARAM wParam, LPARAM lParam) {
    if (message == WM_NCCREATE) {
        auto* create = reinterpret_cast<CREATESTRUCTW*>(lParam);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(create->lpCreateParams));
        return TRUE;
    }
    if (message == WM_NCDESTROY) {
        RemovePropW(hwnd,L"TailRemoteNativeStudioSyntheticCaptureIdentity");
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);
    }
    if (message == WM_ERASEBKGND) return 1;
    if (message == WM_PAINT) {
        const auto* pattern = reinterpret_cast<const Pattern*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        PAINTSTRUCT ps{};
        HDC dc = BeginPaint(hwnd, &ps);
        RECT client{};
        if (pattern && dc && GetClientRect(hwnd, &client)) {
            const LONG x = (client.right - client.left) / 2;
            const LONG y = (client.bottom - client.top) / 2;
            RECT boxes[4] = {{0,0,x,y}, {x,0,client.right,y},
                             {0,y,x,client.bottom}, {x,y,client.right,client.bottom}};
            for (size_t i = 0; i < 4; ++i) {
                HBRUSH brush = CreateSolidBrush((*pattern)[i]);
                if (brush) {
                    FillRect(dc, &boxes[i], brush);
                    DeleteObject(brush);
                }
            }
        }
        EndPaint(hwnd, &ps);
        return 0;
    }
    return DefWindowProcW(hwnd, message, wParam, lParam);
}

struct Window {
    HWND hwnd = nullptr;
    explicit Window(HWND h) : hwnd(h) {}
    ~Window() { if (hwnd && IsWindow(hwnd)) DestroyWindow(hwnd); }
    Window(const Window&) = delete;
    Window& operator=(const Window&) = delete;
};

void pump() {
    MSG msg{};
    // Only this test's creating thread UI queue; no window enumeration.
    while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
void paint(HWND hwnd, const Pattern* pattern) {
    CHECK(IsWindow(hwnd));
    SetWindowLongPtrW(hwnd, GWLP_USERDATA,
                      reinterpret_cast<LONG_PTR>(const_cast<Pattern*>(pattern)));
    CHECK(RedrawWindow(hwnd, nullptr, nullptr, RDW_INVALIDATE | RDW_UPDATENOW));
    pump();
}

HWND createSynthetic(int x, int y, const Pattern* pattern) {
    // Ordinary visible root-level application HWND, not a tool/owned
    // popup (which WGC can reject). Borderless *window style* gives known
    // dimensions; the OS WGC capture-indicator setting is untouched.
    HWND hwnd = CreateWindowExW(WS_EX_APPWINDOW,
        wgc::syntheticWindowClass, L"Native studio synthetic capture fixture",
        WS_POPUP | WS_VISIBLE, x, y, static_cast<int>(width), static_cast<int>(height),
        nullptr, nullptr, GetModuleHandleW(nullptr), const_cast<Pattern*>(pattern));
    if (hwnd) {
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        paint(hwnd, pattern);
    }
    return hwnd;
}

bool nearColor(const uint8_t* bgra, COLORREF expected) {
    constexpr int tolerance = 24;
    return std::abs(int(bgra[2]) - int(GetRValue(expected))) <= tolerance &&
           std::abs(int(bgra[1]) - int(GetGValue(expected))) <= tolerance &&
           std::abs(int(bgra[0]) - int(GetBValue(expected))) <= tolerance;
}

bool patternMatches(const wgc::Frame& f, const Pattern& expected) {
    if (f.width != width || f.height != height ||
        f.bgra.size() != static_cast<size_t>(width) * height * 4) return false;
    // Sample only interior quadrant centers, away from OS capture border
    // and compositor edge pixels; never persist or print a captured image.
    for (uint32_t i = 0; i < 4; ++i) {
        uint32_t x = (i % 2 ? 3 : 1) * width / 4;
        uint32_t y = (i / 2 ? 3 : 1) * height / 4;
        if (!nearColor(f.bgra.data() + (static_cast<size_t>(y) * width + x) * 4, expected[i]))
            return false;
    }
    return true;
}

struct Seen { int64_t timestamp = 0; uint64_t sequence = 0; };
void awaitPattern(wgc::OwnedWindowCapture& capture, cap::SourcePolicy& policy,
                  const cap::Lease& lease, HWND target, const Pattern& expected,
                  Seen& seen) {
    const auto deadline = std::chrono::steady_clock::now() + 6s;
    bool gotAny = false;
    do {
        paint(target, &expected);
        const auto result = capture.next(300ms);
        if (result == wgc::Result::timeout) continue;
        if (result != wgc::Result::ok) {
            std::fprintf(stderr, "WGC read failure: %s\n", capture.reason().c_str());
            fail("capture unexpectedly failed while exact lease was live");
        }
        gotAny = true;
        const auto& f = capture.frame();
        CHECK(f.width == width && f.height == height);
        CHECK(f.bgra.size() == static_cast<size_t>(width) * height * 4);
        CHECK(f.timestamp100ns > 0 && f.timestamp100ns > seen.timestamp);
        CHECK(f.sequence > seen.sequence);
        auto meta = policy.takeLatest(lease);
        CHECK(meta && meta->width == width && meta->height == height);
        CHECK(meta->format == cap::PixelFormat::BGRA8);
        CHECK(meta->timestampNs == static_cast<uint64_t>(f.timestamp100ns) * 100u);
        CHECK(meta->sequence == f.sequence);
        CHECK(!policy.takeLatest(lease));
        seen = {f.timestamp100ns, f.sequence};
        if (patternMatches(f, expected)) return;
        // A compositor may queue the previous pattern or a startup frame.
        // If it never produces the new synthetic pattern, that's a failure
        // (not a platform skip), including decoy/black/incorrect pixels.
    } while (std::chrono::steady_clock::now() < deadline);
    fail(gotAny ? "WGC produced frames but not the expected painted pixels"
                : "WGC supported and started but no frame arrived within deadline");
}
} // namespace


namespace {
using Microsoft::WRL::ComPtr;
void hr(HRESULT value, const char* name) {
    if (FAILED(value)) { std::fprintf(stderr,"[MF] %s: 0x%08lx\n",name,(unsigned long)value); fail(name); }
}
uint8_t clipped(int x) { return static_cast<uint8_t>(std::clamp(x,0,255)); }
std::vector<uint8_t> nv12(const wgc::Frame& f) {
    CHECK(f.width==width && f.height==height && f.bgra.size()==width*height*4);
    std::vector<uint8_t> out(width*height*3/2);
    // Limited-range BT.601 for the synthetic SD fixture. Input is captured
    // BGRA, not a reconstruction from the expected pattern.
    for (uint32_t y=0;y<height;++y) for (uint32_t x=0;x<width;++x) {
        const auto* p=f.bgra.data()+(y*width+x)*4;
        out[y*width+x]=clipped(((66*p[2]+129*p[1]+25*p[0]+128)>>8)+16);
    }
    for (uint32_t y=0;y<height;y+=2) for (uint32_t x=0;x<width;x+=2) {
        int r=0,g=0,b=0;
        for (uint32_t j=0;j<2;++j) for(uint32_t i=0;i<2;++i) {
            const auto* p=f.bgra.data()+((y+j)*width+x+i)*4;
            b+=p[0];g+=p[1];r+=p[2];
        }
        r=(r+2)/4;g=(g+2)/4;b=(b+2)/4;
        const size_t k=width*height+(y/2)*width+x;
        out[k]=clipped(((-38*r-74*g+112*b+128)>>8)+128);
        out[k+1]=clipped(((112*r-94*g-18*b+128)>>8)+128);
    }
    return out;
}
void mediaType(IMFMediaType* type, const GUID& subtype) {
    hr(type->SetGUID(MF_MT_MAJOR_TYPE,MFMediaType_Video),"major");
    hr(type->SetGUID(MF_MT_SUBTYPE,subtype),"subtype");
    hr(MFSetAttributeSize(type,MF_MT_FRAME_SIZE,width,height),"frame size");
    hr(MFSetAttributeRatio(type,MF_MT_FRAME_RATE,30,1),"frame rate");
    hr(MFSetAttributeRatio(type,MF_MT_PIXEL_ASPECT_RATIO,1,1),"SAR");
    hr(type->SetUINT32(MF_MT_INTERLACE_MODE,MFVideoInterlace_Progressive),"progressive");
}
bool hasNal(const std::vector<uint8_t>& v,uint8_t type) {
    for (size_t i=0;i+3<v.size();++i) {
        if(v[i]!=0||v[i+1]!=0)continue;
        size_t n=v[i+2]==1?3:(i+4<v.size()&&v[i+2]==0&&v[i+3]==1?4:0);
        if(n&&(v[i+n]&31)==type)return true;
    }
    return false;
}
std::vector<uint8_t> annexB(std::vector<uint8_t> v) {
    if(v.size()>=4 && v[0]==0&&v[1]==0&&(v[2]==1||(v[2]==0&&v[3]==1)))return v;
    // Some encoders emit four-byte length-prefixed output.
    std::vector<uint8_t> out;
    for(size_t p=0;p<v.size();) {
        CHECK(v.size()-p>=4);
        uint32_t n=uint32_t(v[p])<<24|uint32_t(v[p+1])<<16|uint32_t(v[p+2])<<8|v[p+3];
        p+=4;CHECK(n>0&&n<=v.size()-p);
        out.insert(out.end(),{0,0,0,1});
        out.insert(out.end(),v.begin()+p,v.begin()+p+n);p+=n;
    }
    return out;
}
std::vector<uint8_t> encodeIdr(const wgc::Frame& frame) {
    // Enumerate only synchronous software NV12->H264 MFTs; no OpenH264
    // fallback, no hardware API probing beyond MF's software list.
    MFT_REGISTER_TYPE_INFO inInfo{MFMediaType_Video,MFVideoFormat_NV12};
    MFT_REGISTER_TYPE_INFO outInfo{MFMediaType_Video,MFVideoFormat_H264};
    IMFActivate** activations=nullptr;UINT32 count=0;
    hr(MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER,MFT_ENUM_FLAG_SYNCMFT|MFT_ENUM_FLAG_SORTANDFILTER,
                 &inInfo,&outInfo,&activations,&count),"MFTEnumEx software encoder");
    CHECK(count>0 && activations!=nullptr);
    ComPtr<IMFTransform> enc;
    for(UINT32 i=0;i<count;++i) {
        if(!enc) {
            ComPtr<IMFTransform> candidate;
            if(SUCCEEDED(activations[i]->ActivateObject(IID_PPV_ARGS(&candidate)))) enc=std::move(candidate);
        }
        activations[i]->Release();
    }
    CoTaskMemFree(activations);CHECK(enc);
    ComPtr<IMFMediaType> outType,inType;
    hr(MFCreateMediaType(&outType),"MF output type");
    mediaType(outType.Get(),MFVideoFormat_H264);
    hr(outType->SetUINT32(MF_MT_AVG_BITRATE,700000),"bitrate");
    hr(outType->SetUINT32(MF_MT_MPEG2_PROFILE,eAVEncH264VProfile_Base),"baseline");
    hr(enc->SetOutputType(0,outType.Get(),0),"set output before input");
    hr(MFCreateMediaType(&inType),"MF input type");
    mediaType(inType.Get(),MFVideoFormat_NV12);
    hr(inType->SetUINT32(MF_MT_DEFAULT_STRIDE,width),"stride");
    hr(inType->SetUINT32(MF_MT_SAMPLE_SIZE,width*height*3/2),"size");
    hr(inType->SetUINT32(MF_MT_FIXED_SIZE_SAMPLES,TRUE),"fixed size");
    hr(inType->SetUINT32(MF_MT_ALL_SAMPLES_INDEPENDENT,TRUE),"independent input");
    hr(enc->SetInputType(0,inType.Get(),0),"set NV12 input");
    hr(enc->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,0),"begin stream");
    hr(enc->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM,0),"start stream");
    auto data=nv12(frame);
    ComPtr<IMFSample> input;ComPtr<IMFMediaBuffer> buffer;
    hr(MFCreateSample(&input),"create input sample");
    hr(MFCreateMemoryBuffer(static_cast<DWORD>(data.size()),&buffer),"create NV12 buffer");
    BYTE* p=nullptr;hr(buffer->Lock(&p,nullptr,nullptr),"lock NV12");
    std::memcpy(p,data.data(),data.size());hr(buffer->Unlock(),"unlock NV12");
    hr(buffer->SetCurrentLength(static_cast<DWORD>(data.size())),"input length");
    hr(input->AddBuffer(buffer.Get()),"attach input buffer");
    hr(input->SetSampleTime(0),"sample time");
    hr(input->SetSampleDuration(333333),"sample duration");
    hr(enc->ProcessInput(0,input.Get(),0),"encode input");
    hr(enc->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM,0),"end input");
    hr(enc->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN,0),"drain encoder");
    std::vector<uint8_t> encoded;
    for(unsigned iteration=0;iteration<10;++iteration){
        MFT_OUTPUT_STREAM_INFO info{};hr(enc->GetOutputStreamInfo(0,&info),"output stream info");
        ComPtr<IMFSample> supplied;
        if(!(info.dwFlags&MFT_OUTPUT_STREAM_PROVIDES_SAMPLES)) {
            ComPtr<IMFMediaBuffer> out;
            hr(MFCreateSample(&supplied),"create output sample");
            hr(MFCreateMemoryBuffer(std::max<DWORD>(info.cbSize,1048576),&out),"create output buffer");
            hr(supplied->AddBuffer(out.Get()),"attach output buffer");
        }
        MFT_OUTPUT_DATA_BUFFER result{};result.dwStreamID=0;result.pSample=supplied.Get();
        DWORD flags=0;HRESULT got=enc->ProcessOutput(0,1,&result,&flags);
        if(result.pEvents)result.pEvents->Release();
        ComPtr<IMFSample> returned;
        if(result.pSample==supplied.Get())returned=supplied;
        else if(result.pSample)returned.Attach(result.pSample);
        if(got==MF_E_TRANSFORM_NEED_MORE_INPUT)break;
        if(got==MF_E_TRANSFORM_STREAM_CHANGE){
            ComPtr<IMFMediaType> next;hr(enc->GetOutputAvailableType(0,0,&next),"renegotiate");
            hr(enc->SetOutputType(0,next.Get(),0),"updated output type");continue;
        }
        hr(got,"process encoded sample");CHECK(returned);
        ComPtr<IMFMediaBuffer> contiguous;hr(returned->ConvertToContiguousBuffer(&contiguous),"contiguous");
        BYTE* bytes=nullptr;DWORD len=0;hr(contiguous->Lock(&bytes,nullptr,&len),"lock encoded sample");
        CHECK(len>0 && len<=13000);
        std::vector<uint8_t> one(bytes,bytes+len);hr(contiguous->Unlock(),"unlock encoded");
        one=annexB(std::move(one));encoded.insert(encoded.end(),one.begin(),one.end());
        if(hasNal(encoded,5))break;
    }
    // MF exposes SPS/PPS in the sequence-header attribute on negotiated type.
    if(!hasNal(encoded,7)||!hasNal(encoded,8)){
        ComPtr<IMFMediaType> negotiated;hr(enc->GetOutputCurrentType(0,&negotiated),"negotiated encoder type");
        UINT32 size=0;hr(negotiated->GetBlobSize(MF_MT_MPEG_SEQUENCE_HEADER,&size),"SPS/PPS size");
        CHECK(size>0&&size<=4096);
        std::vector<uint8_t> header(size);hr(negotiated->GetBlob(MF_MT_MPEG_SEQUENCE_HEADER,header.data(),size,nullptr),"SPS/PPS");
        if(header.size()>=7&&header[0]==1){
            std::vector<uint8_t> bytes;size_t off=6;
            auto appendNals=[&](unsigned count){
                for(unsigned i=0;i<count;++i){
                    CHECK(off+2<=header.size());size_t n=(size_t(header[off])<<8)|header[off+1];off+=2;
                    CHECK(n>0&&n<=header.size()-off);bytes.insert(bytes.end(),{0,0,0,1});
                    bytes.insert(bytes.end(),header.begin()+off,header.begin()+off+n);off+=n;
                }
            };
            appendNals(header[5]&31);CHECK(off<header.size());unsigned ppsCount=header[off++];appendNals(ppsCount);
            header=std::move(bytes);
        }else header=annexB(std::move(header));
        header.insert(header.end(),encoded.begin(),encoded.end());encoded=std::move(header);
    }
    CHECK(hasNal(encoded,5)&&hasNal(encoded,7)&&hasNal(encoded,8));
    // Standard filler NAL, only to exercise actual multi-fragment reassembly.
    if(encoded.size()<1600){
        size_t gap=1600-encoded.size();encoded.insert(encoded.end(),{0,0,0,1,12});
        encoded.insert(encoded.end(),gap,0xff);encoded.push_back(0x80);
    }
    CHECK(encoded.size()<=13000);
    return encoded;
}
template<class T> void scalar(T x) { CHECK(std::fwrite(&x,sizeof(x),1,stdout)==1); }
void tag(const char* x) { CHECK(std::fwrite(x,1,4,stdout)==4); }
void flush() {CHECK(std::fflush(stdout)==0);}
}
int main(int argc,char** argv){
    CHECK(argc==2 && std::strcmp(argv[1],"--synthetic-only")==0);
    CHECK(_setmode(_fileno(stdin),_O_BINARY)>=0);
    CHECK(_setmode(_fileno(stdout),_O_BINARY)>=0);
    std::string availability;
    CHECK(wgc::interactiveEnvironment(availability)==wgc::Result::ok);
    (void)SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    WNDCLASSEXW cls{};cls.cbSize=sizeof(cls);cls.lpfnWndProc=paintWindow;cls.hInstance=GetModuleHandleW(nullptr);cls.lpszClassName=wgc::syntheticWindowClass;
    CHECK(RegisterClassExW(&cls));
    Window target(createSynthetic(45,50,&first)),other(createSynthetic(405,50,&decoy));
    CHECK(target.hwnd&&other.hwnd);
    CHECK(wgc::bindSyntheticWindow(target.hwnd,targetToken));CHECK(wgc::bindSyntheticWindow(other.hwnd,decoyToken));
    cap::SourcePolicy policy;wgc::OwnedWindowCapture capture;
    CHECK(policy.select(cap::Origin::Local,cap::Track::Screen,{cap::SourceKind::Window,targetToken,width,height}));
    CHECK(!policy.grant(cap::Origin::Remote,cap::Track::Screen,1));
    CHECK(capture.start(target.hwnd,targetToken,policy,{})==wgc::Result::denied);
    auto lease=policy.grant(cap::Origin::Local,cap::Track::Screen,1);CHECK(lease);
    CHECK(!policy.grantInput(cap::Origin::Local,*lease));CHECK(capture.start(other.hwnd,targetToken,policy,*lease)==wgc::Result::denied);
    CHECK(capture.start(target.hwnd,targetToken,policy,*lease)==wgc::Result::ok);
    hr(MFStartup(MF_VERSION),"MFStartup");
    Seen seen{};bool stopped=false;unsigned frames=0;unsigned patternMask=0;
    for(int cmd;(cmd=std::fgetc(stdin))!=EOF;){
        if(cmd=='Q')break;
        if(cmd=='R'||cmd=='C'){
            CHECK(!stopped);CHECK(IsWindow(other.hwnd));
            if(cmd=='R'){
                CHECK(policy.revoke(cap::Origin::Local,cap::Track::Screen));CHECK(IsWindow(target.hwnd));
                CHECK(capture.next(100ms)==wgc::Result::denied);
            }else{
                CHECK(DestroyWindow(target.hwnd));target.hwnd=nullptr;pump();
                CHECK(capture.next(200ms)==wgc::Result::lost);
            }
            CHECK(!policy.valid(*lease)&&capture.frame().bgra.empty()&&!policy.takeLatest(*lease));
            CHECK(capture.next(100ms)==wgc::Result::denied);
            CHECK(IsWindow(other.hwnd));
            stopped=true;tag("STOP");scalar<uint64_t>(lease->generation);scalar<uint32_t>(frames);scalar<uint32_t>(patternMask);flush();continue;
        }
        CHECK(cmd=='A'||cmd=='B');
        if(stopped){tag("DENY");flush();continue;}
        const Pattern& expected=cmd=='A'?first:second;
        awaitPattern(capture,policy,*lease,target.hwnd,expected,seen);
        const auto& frame=capture.frame();CHECK(policy.valid(*lease)&&patternMatches(frame,expected));
        auto au=encodeIdr(frame);
        // Final gate on the exact immutable grant immediately before any
        // encoded bytes can leave this helper.
        CHECK(policy.valid(*lease)&&IsWindow(target.hwnd)&&capture.frame().sequence==seen.sequence);
        ++frames;patternMask|=cmd=='A'?1u:2u;
        tag("FRM1");scalar<uint64_t>(lease->generation);scalar<uint64_t>(seen.sequence);
        scalar<uint64_t>(static_cast<uint64_t>(seen.timestamp));
        scalar<uint32_t>(cmd=='A'?1u:2u);scalar<uint32_t>(static_cast<uint32_t>(au.size()));
        CHECK(std::fwrite(au.data(),1,au.size(),stdout)==au.size());flush();
    }
    capture.revoke();hr(MFShutdown(),"MFShutdown");
    return stopped&&frames>=2&&patternMask==3?0:1;
}
