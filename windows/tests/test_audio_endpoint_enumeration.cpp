#include "../host/rtc/Loopback.h"
#include <algorithm>
#include <cassert>
#include <cstdio>

// Actual Windows MMDevice discovery without opening any endpoint or device
// capture, without accessing microphones or altering the OS audio defaults.
int main(){
    const auto render=tv::audioRenderEndpoints();
    const auto capture=tv::audioCaptureEndpoints();
    auto validate=[](const auto& list){
        assert(std::count_if(list.begin(),list.end(),[](const auto& e){return e.isDefault;})<=1);
        for(const auto& item:list){
            assert(!item.id.empty()&&!item.name.empty());
            assert(std::count_if(list.begin(),list.end(),[&](const auto& e){return item.id==e.id;})==1);
        }
    };
    validate(render);validate(capture);
    const auto initial=tv::audioRenderSelection();
    assert(!initial.explicitSelection());
    assert(!tv::setAudioRenderSelection(L"tailremote-invalid-test-render-endpoint")&&tv::audioRenderSelectionCurrent(initial));
    for(const auto& item:capture)
        assert(!tv::setAudioRenderSelection(item.id)); // capture cannot become render
    // Hosted runners need not expose real physical devices. If an active
    // render endpoint exists, verify selecting/resetting never changes OS default.
    if(!render.empty()){
        const auto candidate=render.front();
        if(tv::setAudioRenderSelection(candidate.id)){
            const auto chosen=tv::audioRenderSelection();
            assert(chosen.explicitSelection()&&chosen.id==candidate.id&&!tv::audioRenderSelectionCurrent(initial));
            const auto after=tv::audioRenderEndpoints();
            auto defaultId=[](const auto& list){
                const auto it=std::find_if(list.begin(),list.end(),[](const auto& e){return e.isDefault;});
                return it==list.end()?std::wstring{}:it->id;
            };
            assert(defaultId(after)==defaultId(render));
            assert(tv::setAudioRenderSelection(L"")&&!tv::audioRenderSelectionCurrent(chosen));
            assert(!tv::audioRenderSelection().explicitSelection());
        } else {
            // Device may disappear between enumeration and validation; that
            // case must fail without selecting another endpoint.
            assert(tv::audioRenderSelectionCurrent(initial));
        }
    }
    std::printf("Windows active endpoint enumeration: %zu render, %zu capture (no devices opened)\n",render.size(),capture.size());
}
