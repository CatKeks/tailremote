#pragma once
#include <algorithm>
#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <vector>
#include <utility>

namespace tv {
// Local MMDevice IDs are opaque and are never serialized to remote viewers.
struct AudioRenderEndpoint { std::wstring id,name; bool isDefault=false; };
using AudioCaptureEndpoint = AudioRenderEndpoint;
struct AudioRenderSelection {
    std::wstring id,name; // empty ID = follow Windows' existing default render endpoint
    uint64_t epoch=0;
    bool explicitSelection() const { return !id.empty(); }
};

// Process-local choice only. A selection change invalidates every prior
// session snapshot, even if the same endpoint is later selected again.
// Device lists must come from the local active WASAPI render enumeration.
class AudioRenderSelectionModel {
public:
    AudioRenderSelection snapshot() const {
        std::lock_guard lock(mutex_);
        return selected_;
    }
    bool current(const AudioRenderSelection& selection) const {
        return selection.epoch==epoch_.load(std::memory_order_acquire);
    }
    bool select(const std::wstring& id,const std::vector<AudioRenderEndpoint>& active) {
        if(id.size()>4096u||id.find(L'\0')!=std::wstring::npos)return false;
        std::wstring name;
        if(!id.empty()){
            const auto found=std::find_if(active.begin(),active.end(),[&](const auto& e){return e.id==id;});
            if(found==active.end()||found->name.empty())return false;
            name=found->name;
        }
        std::lock_guard lock(mutex_);
        if(selected_.id==id&&selected_.name==name)return true;
        const auto next=selected_.epoch+1u;
        selected_={id,std::move(name),next};
        epoch_.store(next,std::memory_order_release);
        return true;
    }
private:
    mutable std::mutex mutex_;
    AudioRenderSelection selected_{L"",L"",1u};
    std::atomic<uint64_t> epoch_{1u};
};
} // namespace tv
