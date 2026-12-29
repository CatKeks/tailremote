// SPDX-License-Identifier: AGPL-3.0-or-later
// No sockets, recording, virtual audio or physical devices. Test AOO callback
// integration solely with artificial block markers and an in-memory path.
#include "aoo.h"
#include "aoo_source.h"
#include "aoo_sink.h"
#include "codec/aoo_pcm.h"
#include <arpa/inet.h>
#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <random>
#include <stdexcept>
#include <thread>
#include <vector>

constexpr int frames=120;
struct Packet {
    std::vector<AooByte> bytes;
    double due;
};
struct Path {
    int minMs,maxMs,lossPermille;
    bool keepOrder;
    double now=0,lastDue=0;
    std::mt19937 rng{711};
    std::vector<Packet> packets;
    unsigned generated=0,delivered=0,drops=0,overflow=0,unexpected=0;
    int maxPacket=0;
    sockaddr_in dest{};
};
static AooInt32 AOO_CALL push(void* user,const AooByte* data,AooInt32 size,
         const void* dest,AooAddrSize len,AooFlag) {
    auto& p=*static_cast<Path*>(user);
    p.generated++;
    if(size<=0||size>1000||len<sizeof(sockaddr_in)||!dest){
        p.unexpected++;return -1;
    }
    const auto* d=static_cast<const sockaddr_in*>(dest);
    if(d->sin_family!=AF_INET||d->sin_addr.s_addr!=p.dest.sin_addr.s_addr||d->sin_port!=p.dest.sin_port){
        p.unexpected++;return -1;
    }
    p.maxPacket=std::max(p.maxPacket,size);
    if(p.lossPermille&&int(p.rng()%1000)<p.lossPermille){
        p.drops++;return size; // caller sees ordinary unreliable delivery
    }
    if(p.packets.size()>=1024){p.overflow++;return size;}
    int dms=p.minMs+int(p.rng()%unsigned(p.maxMs-p.minMs+1));
    double due=p.now + dms*0.001;
    if(p.keepOrder&&due<=p.lastDue)due=p.lastDue+0.000001;
    p.lastDue=due;
    p.packets.push_back(Packet{std::vector<AooByte>(data,data+size),due});
    return size;
}
template<class F> void deliver(Path& p,double now,F handle) {
    p.now=now;
    std::stable_sort(p.packets.begin(),p.packets.end(),[](auto& a,auto& b){return a.due<b.due;});
    size_t i=0;
    while(i<p.packets.size()&&p.packets[i].due<=now) {
        handle(p.packets[i].bytes);
        ++p.delivered;++i;
    }
    p.packets.erase(p.packets.begin(),p.packets.begin()+i);
}
struct Events {int starts=0,underrun=0,overrun=0,dropEvents=0,resendEvents=0;};
static void AOO_CALL event(void* user,const AooEvent* e,AooThreadLevel) {
    auto& s=*static_cast<Events*>(user);
    switch(e->type){
    case kAooEventStreamStart:++s.starts;break;
    case kAooEventBufferUnderrun:++s.underrun;break;
    case kAooEventBufferOverrun:++s.overrun;break;
    case kAooEventBlockDrop:++s.dropEvents;break;
    case kAooEventBlockResend:++s.resendEvents;break;
    default:break;
    }
}
static void check(AooError e,const char* action) {
    if(e!=kAooOk)throw std::runtime_error(std::string(action)+": "+std::to_string(e));
}
static void allowIdle(AooError e,const char* action) {
    if(e!=kAooOk&&e!=kAooErrorIdle)check(e,action);
}
struct Objects {
    AooSource* src=AooSource_new(1);
    AooSink* sink=AooSink_new(2);
    ~Objects(){if(src)AooSource_free(src);if(sink)AooSink_free(sink);}
};
static sockaddr_in address(unsigned port) {
    sockaddr_in a{};a.sin_family=AF_INET;a.sin_addr.s_addr=htonl(INADDR_LOOPBACK);a.sin_port=htons(port);return a;
}
void run(const char* label,int rate,int bits,int minMs,int maxMs,bool keepOrder,int lossPermille,int bufferMS) {
    const int count=2*rate/frames;
    const auto sourceAddr=address(12001),sinkAddr=address(12002);
    Path f{minMs,maxMs,lossPermille,keepOrder};
    Path b{minMs,maxMs,lossPermille,keepOrder};b.rng.seed(1711);
    f.dest=sinkAddr;b.dest=sourceAddr;
    Events events;
    Objects o;
    if(!o.src||!o.sink)throw std::runtime_error("allocate source/sink");
    check(AooSource_setup(o.src,2,rate,frames,kAooFixedBlockSize),"source setup");
    check(AooSink_setup(o.sink,2,rate,frames,kAooFixedBlockSize),"sink setup");
    check(AooSink_setEventHandler(o.sink,event,&events,kAooEventModeCallback),"events");
    check(AooSink_setLatency(o.sink,bufferMS*0.001),"latency");
    // Match clock rates and leave dynamic resampling off for this first test.
    // Quantization/float mixing are measured separately from wire losslessness.
    check(AooSource_setDynamicResampling(o.src,kAooFalse),"source drift off");
    check(AooSink_setDynamicResampling(o.sink,kAooFalse),"sink drift off");
    check(AooSource_setPacketSize(o.src,1000),"source max packet");
    check(AooSink_setPacketSize(o.sink,1000),"sink max packet");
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
    std::array<AooSample,frames> l{},r{},ol{},orr{};
    AooSample* input[]={l.data(),r.data()};AooSample* output[]={ol.data(),orr.data()};
    std::vector<bool> seen(count,false);
    int matched=0,silence=0,nonMarker=0,duplicates=0;
    const double originNtp=aoo_ntpTimeToSeconds(aoo_getCurrentNtpTime());
    const auto origin=std::chrono::steady_clock::now();
    const double period=double(frames)/rate;
    // The logical path uses fixed source/sample timestamps independent of OS
    // scheduling, and wall-clock pacing lets AOO's own timers operate.
    for(int tick=0;tick<count+int(0.65/period);++tick) {
        const double now=tick*period;
        std::this_thread::sleep_until(origin+std::chrono::duration_cast<std::chrono::steady_clock::duration>(std::chrono::duration<double>(now)));
        f.now=b.now=now;
        if(tick<count){
            const AooSample level=AooSample(tick+1)/AooSample(8192);
            l.fill(level);r.fill(-level);
            allowIdle(AooSource_process(o.src,input,frames,aoo_ntpTimeFromSeconds(originNtp+now)),"source process");
        }
        allowIdle(AooSource_send(o.src,push,&f),"source send");
        deliver(f,now,[&](auto& d){allowIdle(AooSink_handleMessage(o.sink,d.data(),int(d.size()),&sourceAddr,sizeof(sourceAddr)),"sink packet");});
        deliver(b,now,[&](auto& d){allowIdle(AooSource_handleMessage(o.src,d.data(),int(d.size()),&sinkAddr,sizeof(sinkAddr)),"source packet");});
        ol.fill(0);orr.fill(0);
        allowIdle(AooSink_process(o.sink,output,frames,aoo_ntpTimeFromSeconds(originNtp+now),nullptr,nullptr),"sink process");
        allowIdle(AooSink_send(o.sink,push,&b),"sink send");
        // Block identity approximation (not integer bit-exact assertion).
        if(std::all_of(ol.begin(),ol.end(),[](float v){return std::abs(v)<0.00007;})){
            ++silence;continue;
        }
        const int id=int(std::lround(ol[frames/2]*8192))-1;
        const double expected=double(id+1)/8192;
        bool good=id>=0&&id<count;
        const double tolerance=0.00005;
        for(int i=0;i<frames&&good;++i){
            good=std::abs(ol[i]-expected)<tolerance && std::abs(orr[i]+expected)<tolerance;
        }
        if(good){
            if(seen[id])++duplicates;
            else{seen[id]=true;++matched;}
        }else ++nonMarker;
    }
    check(AooSource_stopStream(o.src,0),"stop stream");
    std::cout<<"AOO "<<label<<" rate="<<rate<<" bits="<<bits<<" sentBlocks="<<count<<" matchedUniqueBlocks="<<matched
        <<" nonMarkerBlocks="<<nonMarker<<" duplicateBlocks="<<duplicates<<" silentBlocksIncludingPrerollAndDrain="<<silence
        <<" forwardGenerated="<<f.generated<<" forwardDelivered="<<f.delivered<<" injectedForwardLoss="<<f.drops
        <<" replyGenerated="<<b.generated<<" injectedReverseLoss="<<b.drops<<" maxPacket="<<f.maxPacket
        <<" starts="<<events.starts<<" underrunEventsIncludingTail="<<events.underrun
        <<" overrunEvents="<<events.overrun<<" dropEvents="<<events.dropEvents<<" resendEvents="<<events.resendEvents
        <<" queueOverflow="<<f.overflow+b.overflow<<" unexpected="<<f.unexpected+b.unexpected<<std::endl;
    if(f.overflow+b.overflow||f.unexpected+b.unexpected||events.starts<1||matched<count*4/5)
        throw std::runtime_error("callback baseline/safety assertion failed");
}
int main(){
    AooSettings settings;
    check(aoo_initialize(&settings),"initialize");
    try{
        run("local",44100,16,0,0,true,0,60);
        run("fixed50",48000,24,25,25,true,0,100);
        run("reorder",44100,16,25,70,false,0,110);
    }catch(const std::exception& e){std::cerr<<e.what()<<std::endl;aoo_terminate();return 1;}
    aoo_terminate();
}
