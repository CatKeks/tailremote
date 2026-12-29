#include "../../../windows/host/rtc/AudioRenderSelection.h"
#include <cassert>
#include <cstdio>

int main(){
    tv::AudioRenderSelectionModel model;
    const std::vector<tv::AudioRenderEndpoint> available{{L"render-a",L"Same label",true},{L"render-b",L"Same label",false}};
    const auto initial=model.snapshot();
    assert(!initial.explicitSelection()&&model.current(initial));
    assert(!model.select(L"capture-a",available));
    assert(!model.select(std::wstring(L"render-a\0extra",14),available));
    assert(model.current(initial));
    assert(model.select(L"render-b",available));
    const auto second=model.snapshot();
    assert(second.explicitSelection()&&second.id==L"render-b"&&second.name==L"Same label");
    assert(model.current(second)&&!model.current(initial));
    assert(model.select(L"render-b",available)&&model.current(second)); // no-op no disconnect
    assert(!model.select(L"render-b",{available[0]})&&model.current(second)); // removed choice reject, no substitute
    assert(!model.select(L"not-a-render",available)&&model.current(second));
    assert(model.select(L"render-a",available));
    const auto third=model.snapshot();
    assert(third.id==L"render-a"&&!model.current(second));
    assert(model.select(L"render-b",available));
    const auto fourth=model.snapshot();
    assert(fourth.id==second.id&&fourth.epoch!=second.epoch&&!model.current(second));
    assert(model.select(L"",{}));
    const auto restored=model.snapshot();
    assert(!restored.explicitSelection()&&!model.current(initial)&&!model.current(fourth));
    assert(model.select(L"",{})&&model.current(restored));
    std::puts("Audio render selection: exact ID, invalid input, no implicit fallback, epoch revocation PASS");
}
