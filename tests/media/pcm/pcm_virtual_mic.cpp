#include "../../../windows/host/rtc/StudioMicBuffer.h"
#include <cassert>
#include <cstdio>
int main() {
    tv::StudioMicBuffer q;
    int32_t data[240];
    float out[600*2];
    for(auto seq:{1u,0u,2u,4u,5u}){
        for(auto& x:data)x=static_cast<int32_t>(seq+1u)*1000;
        assert(q.push(seq,static_cast<uint64_t>(seq)*120,data,240,1000));
    }
    q.render(out,600,2000);
    for(size_t i=0;i<600;++i) {
        float v=i<360?static_cast<float>((i/120+1)*1000)/32768.0f:
          i<480?0.0f:5000.0f/32768.0f;
        assert(out[i*2]==v&&out[i*2+1]==v);
    }
    tv::StudioMicBuffer stale;
    for(unsigned i=0;i<4;++i) assert(stale.push(i,i*120,data,240,100));
    stale.render(out,120,200000);
    for(size_t i=0;i<240;++i)assert(out[i]==0);
    tv::StudioMicBuffer full;
    for(unsigned i=0;i<32;++i) assert(full.push(i,i*120,data,240,0));
    assert(!full.push(32,3840,data,240,0));
    data[0]=32768;
    assert(!q.push(6,720,data,240,0));
    std::puts("Studio virtual mic bounded reorder, stale/overflow, stereo silence: PASS");
}
