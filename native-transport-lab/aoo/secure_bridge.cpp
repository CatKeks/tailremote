// SPDX-License-Identifier: AGPL-3.0-or-later
// Private synthetic AOO callback worker. No network sockets / device APIs.
// Named source=1 and sink=2 are local logical endpoints; only the authenticated
// outer transport may route the callback bytes back to step().
#ifdef _WIN32
#include <winsock2.h>
#include <fcntl.h>
#include <io.h>
#else
#include <arpa/inet.h>
#endif
#include "aoo.h"
#include "aoo_source.h"
#include "aoo_sink.h"
#include "codec/aoo_pcm.h"
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <iostream>
#include <stdexcept>
#include <string>
#include <utility>
#include <cstdio>
#include <vector>

constexpr int frames=120, maxPacket=1000, maxInput=128, maxOutput=32;
using Bytes=std::vector<AooByte>;
using Packets=std::vector<Bytes>;
static void check(AooError e,const char* action) {
    if(e!=kAooOk)throw std::runtime_error(std::string(action)+": "+std::to_string(e));
}
static void allowIdle(AooError e,const char* action) {
    if(e!=kAooOk&&e!=kAooErrorIdle)check(e,action);
}
static sockaddr_in address(unsigned port) {
    sockaddr_in a{};a.sin_family=AF_INET;a.sin_addr.s_addr=htonl(INADDR_LOOPBACK);a.sin_port=htons(port);return a;
}
struct Batch {
    Packets packets;
    sockaddr_in dest{};
    unsigned unexpected=0,overflow=0;
};
static AooInt32 AOO_CALL push(void* user,const AooByte* data,AooInt32 size,
         const void* dest,AooAddrSize len,AooFlag) {
    auto& p=*static_cast<Batch*>(user);
    if(!data||size<=0||size>maxPacket||len<sizeof(sockaddr_in)||!dest){
        ++p.unexpected;return -1;
    }
    const auto* d=static_cast<const sockaddr_in*>(dest);
    if(d->sin_family!=AF_INET||d->sin_addr.s_addr!=p.dest.sin_addr.s_addr||d->sin_port!=p.dest.sin_port){
        ++p.unexpected;return -1;
    }
    if(p.packets.size()>=maxOutput){++p.overflow;return size;}
    p.packets.emplace_back(data,data+size);return size;
}
struct Stats {
    uint32_t matched=0,silence=0,nonMarker=0,duplicates=0,starts=0,underrun=0,overrun=0,dropEvents=0,resendEvents=0,unexpected=0,overflow=0;
};
static void AOO_CALL event(void* user,const AooEvent* e,AooThreadLevel) {
    auto& s=*static_cast<Stats*>(user);
    switch(e->type){
    case kAooEventStreamStart:++s.starts;break;
    case kAooEventBufferUnderrun:++s.underrun;break;
    case kAooEventBufferOverrun:++s.overrun;break;
    case kAooEventBlockDrop:++s.dropEvents;break;
    case kAooEventBlockResend:++s.resendEvents;break;
    default:break;
    }
}
struct Objects {
    AooSource* src=AooSource_new(1);
    AooSink* sink=AooSink_new(2);
    ~Objects(){if(src)AooSource_free(src);if(sink)AooSink_free(sink);}
};
class Bridge {
    Objects o;
    const sockaddr_in srcAddr=address(12001),sinkAddr=address(12002);
    const int rate,bits,count;
    const double originNtp=aoo_ntpTimeToSeconds(aoo_getCurrentNtpTime());
    unsigned nextTick=0;
    Batch f,b;
    std::array<AooSample,frames> l{},r{},ol{},orr{};
    std::vector<bool> seen;
public:
    Stats stats;
    Bridge(int rate_,int bits_,int count_,int bufferMs):rate(rate_),bits(bits_),count(count_),seen(count_,false) {
        if(!o.src||!o.sink)throw std::runtime_error("allocate source/sink");
        f.dest=sinkAddr;b.dest=srcAddr;
        check(AooSource_setup(o.src,2,rate,frames,kAooFixedBlockSize),"source setup");
        check(AooSink_setup(o.sink,2,rate,frames,kAooFixedBlockSize),"sink setup");
        check(AooSink_setEventHandler(o.sink,event,&stats,kAooEventModeCallback),"events");
        check(AooSink_setLatency(o.sink,bufferMs*0.001),"latency");
        check(AooSource_setDynamicResampling(o.src,kAooFalse),"source drift off");
        check(AooSink_setDynamicResampling(o.sink,kAooFalse),"sink drift off");
        check(AooSource_setPacketSize(o.src,maxPacket),"source max packet");
        check(AooSink_setPacketSize(o.sink,maxPacket),"sink max packet");
        check(AooSource_setResendBufferSize(o.src,0),"source resend off");
        check(AooSink_setResendData(o.sink,kAooFalse),"sink resend off");
        check(AooSource_setBinaryFormat(o.src,kAooTrue),"source binary");
        check(AooSink_setBinaryFormat(o.sink,kAooTrue),"sink binary");
        AooFormatPcm fmt;
        AooFormatPcm_init(&fmt,2,rate,frames,bits==16?kAooPcmInt16:kAooPcmInt24);
        check(AooSource_setFormat(o.src,&fmt.header),"format");
        AooEndpoint ep{&sinkAddr,sizeof(sinkAddr),2};
        check(AooSource_addSink(o.src,&ep,kAooTrue),"add sink");
        check(AooSource_startStream(o.src,0,nullptr),"start stream");
    }
    ~Bridge(){AooSource_stopStream(o.src,0);}
    // All incoming bytes are passed in by the authenticated test harness.
    // Output batches are separate; there is NEVER a direct local source/sink
    // forwarding shortcut. No Go call is made from a real-time callback.
    std::pair<Packets,Packets> step(unsigned tick,const Packets& inboundF,const Packets& inboundB) {
        if(tick!=nextTick++||tick>unsigned(count+rate/frames+2))throw std::runtime_error("step order/bound");
        f.packets.clear();b.packets.clear();
        const auto ntp=aoo_ntpTimeFromSeconds(originNtp+double(tick)*frames/rate);
        if(tick<unsigned(count)){
            const AooSample level=AooSample(tick+1)/AooSample(8192);
            l.fill(level);r.fill(-level);AooSample* input[]={l.data(),r.data()};
            allowIdle(AooSource_process(o.src,input,frames,ntp),"source process");
        }
        allowIdle(AooSource_send(o.src,push,&f),"source send");
        for(const auto& d:inboundF)allowIdle(AooSink_handleMessage(o.sink,d.data(),int(d.size()),&srcAddr,sizeof(srcAddr)),"sink packet");
        for(const auto& d:inboundB)allowIdle(AooSource_handleMessage(o.src,d.data(),int(d.size()),&sinkAddr,sizeof(sinkAddr)),"source packet");
        ol.fill(0);orr.fill(0);AooSample* output[]={ol.data(),orr.data()};
        allowIdle(AooSink_process(o.sink,output,frames,ntp,nullptr,nullptr),"sink process");
        allowIdle(AooSink_send(o.sink,push,&b),"sink send");
        if(std::all_of(ol.begin(),ol.end(),[](float v){return std::abs(v)<0.00007;})){
            ++stats.silence;
        }else{
            const int id=int(std::lround(ol[frames/2]*8192))-1;
            const double expected=double(id+1)/8192;
            bool good=id>=0&&id<count;
            for(int i=0;i<frames&&good;++i)
                good=std::abs(ol[i]-expected)<0.00005 && std::abs(orr[i]+expected)<0.00005;
            if(good){if(seen[id])++stats.duplicates;else{seen[id]=true;++stats.matched;}}
            else ++stats.nonMarker;
        }
        stats.unexpected=f.unexpected+b.unexpected;stats.overflow=f.overflow+b.overflow;
        return {std::move(f.packets),std::move(b.packets)};
    }
};
static uint32_t read32(){
    unsigned char b[4];if(!std::cin.read((char*)b,4))throw std::runtime_error("pipe read");
    return uint32_t(b[0])|(uint32_t(b[1])<<8)|(uint32_t(b[2])<<16)|(uint32_t(b[3])<<24);
}
static void write32(uint32_t x){
    unsigned char b[4]={static_cast<unsigned char>(x),static_cast<unsigned char>(x>>8),static_cast<unsigned char>(x>>16),static_cast<unsigned char>(x>>24)};
    if(!std::cout.write((char*)b,4))throw std::runtime_error("pipe write");
}
static Packets readBatch(){
    uint32_t n=read32();if(n>maxInput)throw std::runtime_error("batch bound");
    Packets out;out.reserve(n);
    for(uint32_t i=0;i<n;++i){
        uint32_t size=read32();if(!size||size>maxPacket)throw std::runtime_error("packet bound");
        Bytes b(size);if(!std::cin.read((char*)b.data(),size))throw std::runtime_error("packet truncated");
        out.push_back(std::move(b));
    }
    return out;
}
static void writeBatch(const Packets& batch){
    write32(uint32_t(batch.size()));
    for(auto& d:batch){write32(uint32_t(d.size()));if(!std::cout.write((const char*)d.data(),d.size()))throw std::runtime_error("packet write");}
}
static void AOO_CALL logMessage(AooLogLevel,const AooChar* message){std::cerr<<message<<'\n';}
int main(int argc,char** argv){
#ifdef _WIN32
    _setmode(_fileno(stdin),_O_BINARY);_setmode(_fileno(stdout),_O_BINARY);
#endif
    std::ios::sync_with_stdio(false);std::cin.tie(nullptr);
    if(argc!=5){std::cerr<<"usage: worker rate bits count buffer_ms\n";return 2;}
    const int rate=std::atoi(argv[1]),bits=std::atoi(argv[2]),count=std::atoi(argv[3]),buffer=std::atoi(argv[4]);
    if((rate!=44100&&rate!=48000)||(bits!=16&&bits!=24)||count<1||count>4000||buffer<40||buffer>200)return 2;
    AooSettings settings;settings.logFunc=logMessage;
    check(aoo_initialize(&settings),"initialize");
    int rc=0;
    try{
        Bridge worker(rate,bits,count,buffer);
        while(true){
            auto tick=read32();
            if(tick==0xffffffffu)break;
            auto inF=readBatch();auto inB=readBatch();
            auto out=worker.step(tick,inF,inB);
            writeBatch(out.first);writeBatch(out.second);
            auto& s=worker.stats;
            for(uint32_t v:{s.matched,s.silence,s.nonMarker,s.duplicates,s.starts,s.underrun,s.overrun,s.dropEvents,s.resendEvents,s.unexpected,s.overflow})write32(v);
            std::cout.flush();
        }
    }catch(const std::exception& e){std::cerr<<e.what()<<std::endl;rc=1;}
    aoo_terminate();return rc;
}
