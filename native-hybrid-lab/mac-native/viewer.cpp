// SPDX-License-Identifier: AGPL-3.0-or-later
// Native device-free viewer sink. No AppKit, AV capture, HAL or default output.
#include <AudioToolbox/AudioToolbox.h>
#include <AudioUnit/AudioUnit.h>
#include <CoreGraphics/CoreGraphics.h>
#include <CoreMedia/CoreMedia.h>
#include <CoreVideo/CoreVideo.h>
#include <VideoToolbox/VideoToolbox.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <deque>
#include <limits>
#include <mutex>
#include <memory>
#include <string>
#include <thread>
#include <vector>

namespace {
using Clock = std::chrono::steady_clock;
constexpr size_t kBytesPerFrame = 4;
constexpr size_t kVideoCap = 24;
constexpr size_t kDecodedCap = 8;
constexpr uint32_t kSlice = 120;
constexpr OSStatus kBadParam = -50;
constexpr uint64_t kHashSeed = 14695981039346656037ull;
void hash(uint64_t &h,const uint8_t *p,size_t n) {
    for (size_t i=0;i<n;++i) { h ^= p[i]; h *= 1099511628211ull; }
}
void diagnostic(const char *where, OSStatus status) {
    std::fprintf(stderr,"mac native sink %s: %d\n",where,(int)status);
}
struct Video {
    uint64_t seq,pts;
    std::vector<uint8_t> data;
};
struct PixelRelease { void operator()(void *p) const { if(p)CFRelease(p); } };
using Pixel = std::unique_ptr<void,PixelRelease>;
struct Decoded { uint64_t seq,pts; Pixel pixel; };
struct NativeReport {
    uint64_t accepted_frames, rendered_frames, callback_frames, underrun_frames,
        underrun_events, peak_audio_frames, audio_overflows, accepted_audio_hash,
        rendered_audio_hash, render_calls, max_audio_late_us, accepted_video,
        decoded_video, drawn_video, video_overflows, peak_video_queue,
        max_av_skew_us, pixel_hash, changed_frames, failures, max_decode_us, max_draw_us, peak_decoded_queue, decoder_prime_us, decoder_sessions;
};

// Every AU in the controlled host fixture is an IDR with SPS/PPS. The parser
// strips start codes and emits only validated length-prefixed VCL/SEI NALs.
bool split(const std::vector<uint8_t> &src,std::vector<uint8_t> &sps,
    std::vector<uint8_t> &pps,std::vector<uint8_t> &avcc) {
    struct Start { size_t begin,header; };
    std::vector<Start> starts;
    for(size_t i=0;i+3<src.size();) {
        size_t n=0;
        if(i+4<src.size() && src[i]==0&&src[i+1]==0&&src[i+2]==0&&src[i+3]==1) n=4;
        else if(src[i]==0&&src[i+1]==0&&src[i+2]==1) n=3;
        if(n) { starts.push_back({i,i+n}); i+=n; } else ++i;
    }
    bool idr=false;
    for(size_t j=0;j<starts.size();++j) {
        size_t a=starts[j].header,z=j+1<starts.size()?starts[j+1].begin:src.size();
        if(a>=z) return false;
        uint8_t kind=src[a]&31;
        if(kind==7) sps.assign(src.begin()+a,src.begin()+z);
        else if(kind==8) pps.assign(src.begin()+a,src.begin()+z);
        else if(kind==5||kind==1||kind==6) {
            uint32_t len=(uint32_t)(z-a);
            avcc.push_back((uint8_t)(len>>24)); avcc.push_back((uint8_t)(len>>16));
            avcc.push_back((uint8_t)(len>>8)); avcc.push_back((uint8_t)len);
            avcc.insert(avcc.end(),src.begin()+a,src.begin()+z);
            idr|=kind==5;
        }
    }
    return idr&&!sps.empty()&&!pps.empty()&&!avcc.empty();
}

class Decoder {
    CMVideoFormatDescriptionRef format=nullptr;
    VTDecompressionSessionRef session=nullptr;
    std::vector<uint8_t> lastSps,lastPps;
    uint64_t sessions=0;
    struct Result { std::mutex m; CVPixelBufferRef image=nullptr; unsigned count=0; OSStatus status=-1; };
    static void callback(void*,void *ref,OSStatus status,VTDecodeInfoFlags,
        CVImageBufferRef image,CMTime,CMTime) {
        Result *r=static_cast<Result*>(ref);
        std::lock_guard<std::mutex> l(r->m);
        ++r->count; r->status=status;
        if(status==noErr&&image&&r->count==1) r->image=(CVPixelBufferRef)CFRetain(image);
    }
    void reset() {
        if(session) { VTDecompressionSessionInvalidate(session); CFRelease(session); session=nullptr; }
        if(format) { CFRelease(format); format=nullptr; }
    }
    bool configure(const std::vector<uint8_t>&sps,const std::vector<uint8_t>&pps) {
        if(session&&sps==lastSps&&pps==lastPps) return true;
        reset();
        const auto started=Clock::now();
        const uint8_t *params[]={sps.data(),pps.data()};
        size_t lengths[]={sps.size(),pps.size()};
        OSStatus e=CMVideoFormatDescriptionCreateFromH264ParameterSets(kCFAllocatorDefault,
            2,params,lengths,4,&format);
        if(e) { diagnostic("format",e); return false; }
        int32_t pixel=(int32_t)kCVPixelFormatType_32BGRA;
        CFNumberRef value=CFNumberCreate(nullptr,kCFNumberSInt32Type,&pixel);
        if(!value) return false;
        const void *keys[]={kCVPixelBufferPixelFormatTypeKey};
        const void *values[]={value};
        CFDictionaryRef attrs=CFDictionaryCreate(nullptr,keys,values,1,
            &kCFTypeDictionaryKeyCallBacks,&kCFTypeDictionaryValueCallBacks);
        CFRelease(value);
        if(!attrs) return false;
        VTDecompressionOutputCallbackRecord rec={callback,nullptr};
        // The lab needs a predictable software decoder on hosted VMs;
        // selecting a physical hardware decoder is a later real-device test.
        const void *specKeys[]={kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder};
        const void *specValues[]={kCFBooleanFalse};
        CFDictionaryRef spec=CFDictionaryCreate(nullptr,specKeys,specValues,1,
            &kCFTypeDictionaryKeyCallBacks,&kCFTypeDictionaryValueCallBacks);
        if(!spec){CFRelease(attrs);return false;}
        e=VTDecompressionSessionCreate(kCFAllocatorDefault,format,spec,attrs,&rec,&session);
        CFRelease(spec);CFRelease(attrs);
        std::fprintf(stderr,"native VT software session init %lld us, status %d\n",
            (long long)std::chrono::duration_cast<std::chrono::microseconds>(Clock::now()-started).count(),(int)e);
        if(e) { diagnostic("VT session",e); return false; }
        lastSps=sps;lastPps=pps;++sessions;return true;
    }
public:
    uint64_t sessionCount() const { return sessions; }
    ~Decoder(){reset();}
    CVPixelBufferRef decode(const Video&v) {
        std::vector<uint8_t>sps,pps,avcc;
        if(!split(v.data,sps,pps,avcc)||!configure(sps,pps)) return nullptr;
        CMBlockBufferRef block=nullptr;
        OSStatus e=CMBlockBufferCreateWithMemoryBlock(kCFAllocatorDefault,nullptr,avcc.size(),
            kCFAllocatorDefault,nullptr,0,avcc.size(),0,&block);
        if(e||!block) { diagnostic("block",e); return nullptr; }
        e=CMBlockBufferReplaceDataBytes(avcc.data(),block,0,avcc.size());
        CMSampleBufferRef sample=nullptr;
        CMSampleTimingInfo timing={CMTimeMake(1,30),CMTimeMake((int64_t)v.pts,1000000),kCMTimeInvalid};
        size_t length=avcc.size();
        if(!e)e=CMSampleBufferCreateReady(kCFAllocatorDefault,block,format,1,1,&timing,1,&length,&sample);
        CFRelease(block);
        if(e||!sample) { diagnostic("sample",e); return nullptr; }
        Result r;VTDecodeInfoFlags flags=0;
        e=VTDecompressionSessionDecodeFrame(session,sample,0,&r,&flags);
        OSStatus wait=VTDecompressionSessionWaitForAsynchronousFrames(session);
        CFRelease(sample);
        if(e||wait) { diagnostic("decode/wait",e?e:wait); reset(); }
        std::lock_guard<std::mutex> l(r.m);
        if(e||wait||r.status!=noErr||r.count!=1||(flags&kVTDecodeInfo_FrameDropped)) {
            if(r.image)CFRelease(r.image);
            return nullptr;
        }
        return r.image; // retained; caller releases
    }
};

// CoreGraphics does the native offscreen presentation. A PPM of the final
// synthetic rendered surface is emitted, not a screenshot of a user desktop.
class Bitmap {
    const size_t width,height;
    std::vector<uint8_t> pixels;
    CGColorSpaceRef colors=nullptr;
    CGContextRef context=nullptr;
    static constexpr CGBitmapInfo info=(CGBitmapInfo)(kCGBitmapByteOrder32Little|kCGImageAlphaPremultipliedFirst);
public:
    Bitmap(size_t w,size_t h):width(w),height(h),pixels(w*h*4) {
        colors=CGColorSpaceCreateDeviceRGB();
        if(colors)context=CGBitmapContextCreate(pixels.data(),w,h,8,w*4,colors,info);
    }
    ~Bitmap(){if(context)CGContextRelease(context);if(colors)CGColorSpaceRelease(colors);}
    bool draw(CVPixelBufferRef pb,uint64_t &digest) {
        if(!context||CVPixelBufferGetWidth(pb)!=width||CVPixelBufferGetHeight(pb)!=height||
            CVPixelBufferGetPixelFormatType(pb)!=kCVPixelFormatType_32BGRA||
            CVPixelBufferLockBaseAddress(pb,kCVPixelBufferLock_ReadOnly)!=kCVReturnSuccess)return false;
        const size_t stride=CVPixelBufferGetBytesPerRow(pb);
        CGDataProviderRef data=CGDataProviderCreateWithData(nullptr,
            CVPixelBufferGetBaseAddress(pb),stride*height,[](void*,const void*,size_t){});
        CGImageRef image=data?CGImageCreate(width,height,8,32,stride,colors,info,data,nullptr,false,kCGRenderingIntentDefault):nullptr;
        if(image){
            CGContextSetBlendMode(context,kCGBlendModeCopy);
            CGContextDrawImage(context,CGRectMake(0,0,width,height),image);
            CGContextFlush(context);
            CGImageRelease(image);
        }
        if(data)CGDataProviderRelease(data);
        CVPixelBufferUnlockBaseAddress(pb,kCVPixelBufferLock_ReadOnly);
        if(!image)return false;
        digest=kHashSeed;hash(digest,pixels.data(),pixels.size());return true;
    }
    bool save(const std::string&path) {
        FILE*f=std::fopen(path.c_str(),"wb");if(!f)return false;
        bool ok=std::fprintf(f,"P6\n%zu %zu\n255\n",width,height)>0;
        for(size_t n=0;ok&&n<pixels.size();n+=4){
            uint8_t rgb[]={pixels[n+2],pixels[n+1],pixels[n]};ok=std::fwrite(rgb,1,3,f)==3;
        }
        return std::fclose(f)==0&&ok;
    }
};

class Sink {
    const uint32_t rate,width,height;
    const uint64_t total;
    const std::string artifact;
    const size_t ringCapacity;
    std::vector<uint8_t> ring;
    size_t readPos=0,writePos=0,used=0;
    std::deque<Video> queue;
    std::deque<Decoded> decoded;
    size_t decodeInFlight=0,drawInFlight=0;
    bool decoderDone=false;
    std::mutex mutex;
    std::condition_variable cv;
    bool eos=false,failed=false,stopped=false;
    NativeReport report{};
    uint8_t callbackScratch[kSlice*kBytesPerFrame]{};
    AudioUnit unit=nullptr;
    bool initialized=false, audioReady=false;
    std::thread audioThread,videoThread,presentationThread;
    Decoder decoder;
    void failLocked(const char*where){
        if(!failed) std::fprintf(stderr,"mac native sink failed: %s; audio in=%llu played=%llu callback=%llu underrun=%llu; video received=%llu decoded=%llu drawn=%llu raw=%zu rendered-wait=%zu decode-in-flight=%zu draw-in-flight=%zu max-decode-us=%llu max-draw-us=%llu\n",where,
            (unsigned long long)report.accepted_frames,(unsigned long long)report.rendered_frames,
            (unsigned long long)report.callback_frames,(unsigned long long)report.underrun_frames,
            (unsigned long long)report.accepted_video,(unsigned long long)report.decoded_video,
            (unsigned long long)report.drawn_video,queue.size(),decoded.size(),decodeInFlight,drawInFlight,
            (unsigned long long)report.max_decode_us,(unsigned long long)report.max_draw_us);
        failed=true;++report.failures;cv.notify_all();
    }
    void fail(const char*where){std::lock_guard<std::mutex> l(mutex);failLocked(where);}
    static OSStatus renderCallback(void*ref,AudioUnitRenderActionFlags*flags,
        const AudioTimeStamp*,UInt32,UInt32 frames,AudioBufferList*buffers) {
        return static_cast<Sink*>(ref)->renderInput(flags,frames,buffers);
    }
    OSStatus renderInput(AudioUnitRenderActionFlags*flags,UInt32 frames,AudioBufferList*buffers) {
        if(!buffers||buffers->mNumberBuffers!=1||frames>kSlice||buffers->mBuffers[0].mNumberChannels!=2)return kBadParam;
        if(!buffers->mBuffers[0].mData){buffers->mBuffers[0].mData=callbackScratch;buffers->mBuffers[0].mDataByteSize=frames*kBytesPerFrame;}
        if(buffers->mBuffers[0].mDataByteSize<frames*kBytesPerFrame)return kBadParam;
        auto*out=(uint8_t*)buffers->mBuffers[0].mData;
        std::lock_guard<std::mutex> l(mutex);
        size_t bytes=(size_t)frames*kBytesPerFrame,ready=std::min(bytes,used);
        size_t first=std::min(ready,ring.size()-readPos);
        std::memcpy(out,ring.data()+readPos,first);
        if(ready>first)std::memcpy(out+first,ring.data(),ready-first);
        readPos=(readPos+ready)%ring.size();used-=ready;
        if(ready<bytes){
            std::memset(out+ready,0,bytes-ready);
            ++report.underrun_events;report.underrun_frames+=(bytes-ready)/kBytesPerFrame;
        }
        if(ready==0 && flags)*flags|=kAudioUnitRenderAction_OutputIsSilence;
        buffers->mBuffers[0].mDataByteSize=(UInt32)bytes;
        report.callback_frames+=frames;return noErr;
    }
    bool initAudio() {
        // GenericOutput is a software AudioUnit driven manually with AudioUnitRender;
        // it neither chooses nor starts a HAL/default physical device.
        AudioComponentDescription d{};
        d.componentType=kAudioUnitType_Output;d.componentSubType=kAudioUnitSubType_GenericOutput;
        d.componentManufacturer=kAudioUnitManufacturer_Apple;
        AudioComponent c=AudioComponentFindNext(nullptr,&d);
        OSStatus e=c?AudioComponentInstanceNew(c,&unit):kBadParam;
        AudioStreamBasicDescription fmt{};
        fmt.mSampleRate=rate;fmt.mFormatID=kAudioFormatLinearPCM;
        fmt.mFormatFlags=kAudioFormatFlagIsSignedInteger|kAudioFormatFlagIsPacked;
        fmt.mBytesPerPacket=4;fmt.mFramesPerPacket=1;fmt.mBytesPerFrame=4;
        fmt.mChannelsPerFrame=2;fmt.mBitsPerChannel=16;
        if(!e)e=AudioUnitSetProperty(unit,kAudioUnitProperty_StreamFormat,kAudioUnitScope_Input,0,&fmt,sizeof(fmt));
        if(!e)e=AudioUnitSetProperty(unit,kAudioUnitProperty_StreamFormat,kAudioUnitScope_Output,0,&fmt,sizeof(fmt));
        AURenderCallbackStruct cb={renderCallback,this};
        if(!e)e=AudioUnitSetProperty(unit,kAudioUnitProperty_SetRenderCallback,kAudioUnitScope_Input,0,&cb,sizeof(cb));
        UInt32 maxFrames=kSlice;
        if(!e)e=AudioUnitSetProperty(unit,kAudioUnitProperty_MaximumFramesPerSlice,kAudioUnitScope_Global,0,&maxFrames,sizeof(maxFrames));
        if(!e)e=AudioUnitInitialize(unit);
        if(e){diagnostic("GenericOutput init",e);return false;}
        initialized=true;return true;
    }
    void audio() {
        { std::unique_lock<std::mutex> l(mutex);
          cv.wait(l,[&]{return failed||eos||used>=size_t(rate*12/100)*kBytesPerFrame;});
          if(failed)return;audioReady=true;cv.notify_all(); }
        auto origin=Clock::now();
        uint64_t played=0;
        uint8_t scratch[kSlice*kBytesPerFrame];
        while(played<total){
            auto next=origin+std::chrono::nanoseconds((int64_t)(played*1000000000ull/rate));
            std::this_thread::sleep_until(next);
            auto late=std::chrono::duration_cast<std::chrono::microseconds>(Clock::now()-next).count();
            {std::lock_guard<std::mutex>l(mutex);if(failed)return;
                report.max_audio_late_us=std::max(report.max_audio_late_us,(uint64_t)std::max<int64_t>(0,late));}
            UInt32 frames=(UInt32)std::min<uint64_t>(kSlice,total-played);
            AudioTimeStamp stamp{};stamp.mSampleTime=(Float64)played;stamp.mFlags=kAudioTimeStampSampleTimeValid;
            AudioBufferList out{};out.mNumberBuffers=1;out.mBuffers[0].mNumberChannels=2;
            out.mBuffers[0].mData=scratch;out.mBuffers[0].mDataByteSize=frames*kBytesPerFrame;
            AudioUnitRenderActionFlags flags=0;
            OSStatus e=AudioUnitRender(unit,&flags,&stamp,0,frames,&out);
            if(e||out.mBuffers[0].mDataByteSize!=frames*kBytesPerFrame||out.mBuffers[0].mData!=scratch){
                diagnostic("GenericOutput render",e);fail("audio render");return;
            }
            played+=frames;
            {std::lock_guard<std::mutex>l(mutex);
                hash(report.rendered_audio_hash,scratch,frames*kBytesPerFrame);
                report.rendered_frames=played;++report.render_calls;cv.notify_all();}
        }
    }
    void videoWorker() {
        for(;;){
            Video v;
            {std::unique_lock<std::mutex>l(mutex);
                cv.wait(l,[&]{return failed||
                    (!queue.empty()&&decoded.size()<kDecodedCap)||(queue.empty()&&eos);});
                if(failed)return;
                if(queue.empty()&&eos){decoderDone=true;cv.notify_all();return;}
                v=std::move(queue.front());queue.pop_front();++decodeInFlight;}
            auto started=Clock::now();
            Pixel pb(decoder.decode(v));
            uint64_t elapsed=(uint64_t)std::chrono::duration_cast<std::chrono::microseconds>(Clock::now()-started).count();
            {std::lock_guard<std::mutex>l(mutex);
                --decodeInFlight;report.max_decode_us=std::max(report.max_decode_us,elapsed);report.decoder_sessions=decoder.sessionCount();
                if(failed)return;if(!pb){failLocked("VideoToolbox decode");return;}
                if(elapsed>40000)std::fprintf(stderr,"native VT slow decode seq=%llu elapsed=%llu us\n",
                    (unsigned long long)v.seq,(unsigned long long)elapsed);
                ++report.decoded_video;decoded.push_back({v.seq,v.pts,std::move(pb)});
                report.peak_decoded_queue=std::max(report.peak_decoded_queue,(uint64_t)decoded.size());cv.notify_all();}
        }
    }
    void presentationWorker() {
        Bitmap surface(width,height);
        uint64_t previous=0;
        for(;;){
            Decoded v{};
            {std::unique_lock<std::mutex>l(mutex);
                cv.wait(l,[&]{return failed||(!decoded.empty()&&audioReady&&
                    report.rendered_frames*1000000ull/rate>=decoded.front().pts)||
                    (decoded.empty()&&decoderDone);});
                if(failed)return;
                if(decoded.empty()&&decoderDone)break;
                v=std::move(decoded.front());decoded.pop_front();++drawInFlight;cv.notify_all();}
            uint64_t digest=0;
            auto started=Clock::now();
            bool ok=surface.draw((CVPixelBufferRef)v.pixel.get(),digest);
            uint64_t elapsed=(uint64_t)std::chrono::duration_cast<std::chrono::microseconds>(Clock::now()-started).count();
            {std::lock_guard<std::mutex>l(mutex);
                --drawInFlight;report.max_draw_us=std::max(report.max_draw_us,elapsed);
                if(!ok){failLocked("CoreGraphics render");return;}
                uint64_t ap=report.rendered_frames*1000000ull/rate;
                uint64_t skew=ap>v.pts?ap-v.pts:v.pts-ap;
                report.max_av_skew_us=std::max(report.max_av_skew_us,skew);
                report.pixel_hash=digest;
                if(report.drawn_video&&digest!=previous)++report.changed_frames;
                previous=digest;++report.drawn_video;cv.notify_all();}
        }
        if(!surface.save(artifact))fail("render artifact");
    }
public:
    Sink(uint32_t r,uint32_t w,uint32_t h,uint64_t n,std::string path)
        :rate(r),width(w),height(h),total(n),artifact(std::move(path)),
        ringCapacity((size_t)r/2),ring(ringCapacity*kBytesPerFrame) {
        report.accepted_audio_hash=report.rendered_audio_hash=kHashSeed;
    }
    bool start(const uint8_t*prime,size_t primeLen){
        if(!prime||!primeLen||primeLen>65536)return false;
        // A separate locally generated flat-grey IDR initializes Apple's
        // decoder before PLAY. Its pixels never enter the presentation queue,
        // frame counts or transport hash. Report startup cost explicitly.
        auto start=Clock::now();
        Video warmup{0,0,std::vector<uint8_t>(prime,prime+primeLen)};
        Pixel warm(decoder.decode(warmup));
        report.decoder_prime_us=(uint64_t)std::chrono::duration_cast<std::chrono::microseconds>(Clock::now()-start).count();
        report.decoder_sessions=decoder.sessionCount();
        std::fprintf(stderr,"native decoder prime completed=%d elapsed=%llu us sessions=%llu\n",
            !!warm,(unsigned long long)report.decoder_prime_us,(unsigned long long)report.decoder_sessions);
        if(!warm)return false;
        warm.reset();
        if(!initAudio())return false;
        try{
            audioThread=std::thread([this]{try{audio();}catch(...){fail("audio exception");}});
            videoThread=std::thread([this]{try{videoWorker();}catch(...){fail("video decode exception");}});
            presentationThread=std::thread([this]{try{presentationWorker();}catch(...){fail("video presentation exception");}});
        }catch(...){fail("worker launch");return false;}
        return true;
    }
    int pushAudio(const uint8_t*p,size_t n,uint64_t pos){
        std::lock_guard<std::mutex>l(mutex);
        if(failed||eos||!p||n==0||n%4||pos!=report.accepted_frames||n/4>total-pos)return -1;
        if(n>ring.size()-used){++report.audio_overflows;failLocked("bounded PCM ring full");return -4;}
        size_t first=std::min(n,ring.size()-writePos);
        std::memcpy(ring.data()+writePos,p,first);
        if(n>first)std::memcpy(ring.data(),p+first,n-first);
        writePos=(writePos+n)%ring.size();used+=n;
        hash(report.accepted_audio_hash,p,n);report.accepted_frames+=n/4;
        report.peak_audio_frames=std::max(report.peak_audio_frames,(uint64_t)(used/4));
        cv.notify_all();return 0;
    }
    int pushVideo(const uint8_t*p,size_t n,uint64_t seq,uint64_t pts){
        std::lock_guard<std::mutex>l(mutex);
        if(failed||eos||!p||!n||n>65536||pts>=total*1000000ull/rate)return -1;
        if(queue.size()+decoded.size()+decodeInFlight+drawInFlight>=kVideoCap){++report.video_overflows;failLocked("bounded combined video queue full");return -4;}
        queue.push_back({seq,pts,std::vector<uint8_t>(p,p+n)});
        ++report.accepted_video;report.peak_video_queue=std::max(report.peak_video_queue,(uint64_t)(queue.size()+decoded.size()+decodeInFlight+drawInFlight));
        cv.notify_all();return 0;
    }
    void finish(NativeReport*out,bool cancel=false){
        {std::lock_guard<std::mutex>l(mutex);if(stopped){if(out)*out=report;return;}
            eos=true;if(cancel)failed=true;
            if(!cancel&&report.accepted_frames!=total)failLocked("premature EOS");
            cv.notify_all();}
        if(audioThread.joinable())audioThread.join();
        if(videoThread.joinable())videoThread.join();
        if(presentationThread.joinable())presentationThread.join();
        {std::lock_guard<std::mutex>l(mutex);stopped=true;if(!cancel&&used!=0)failLocked("PCM final ring not drained");if(out)*out=report;}
    }
    ~Sink(){finish(nullptr,true);if(initialized)AudioUnitUninitialize(unit);if(unit)AudioComponentInstanceDispose(unit);}
};
}
extern "C" void* trv_mac_create(uint32_t rate,uint32_t w,uint32_t h,uint64_t n,const char*path,const uint8_t*prime,size_t primeLen) noexcept {
    if((rate!=44100&&rate!=48000)||w!=320||h!=240||!n||n>rate*12ull||!path||!*path)return nullptr;
    try{auto*s=new Sink(rate,w,h,n,path);if(s->start(prime,primeLen))return s;delete s;}catch(...){}
    return nullptr;
}
extern "C" int trv_mac_audio(void*s,const uint8_t*p,size_t n,uint64_t pos) noexcept {
    try{return s?static_cast<Sink*>(s)->pushAudio(p,n,pos):-1;}catch(...){return -1;}
}
extern "C" int trv_mac_video(void*s,const uint8_t*p,size_t n,uint64_t seq,uint64_t pts) noexcept {
    try{return s?static_cast<Sink*>(s)->pushVideo(p,n,seq,pts):-1;}catch(...){return -1;}
}
extern "C" int trv_mac_finish(void*s,NativeReport*out) noexcept {
    if(!s||!out)return -1;
    try{static_cast<Sink*>(s)->finish(out);return out->failures?-1:0;}catch(...){return -1;}
}
extern "C" void trv_mac_destroy(void*s) noexcept {delete static_cast<Sink*>(s);}
