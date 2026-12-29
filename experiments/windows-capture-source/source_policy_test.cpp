#include "source_policy.h"

#include <cstdlib>
#include <future>
#include <iostream>
#include <thread>
#include <type_traits>

using namespace studio::capture;

namespace {
void require(bool condition, const char* message) {
    if (!condition) {
        std::cerr << "FAIL: " << message << '\n';
        std::abort();
    }
}
constexpr Origin Local = Origin::Local, Remote = Origin::Remote;
constexpr Track Screen = Track::Screen, Camera = Track::Camera;
constexpr Source monitor{SourceKind::Monitor, 101, 1920, 1080};
constexpr Source window{SourceKind::Window, 202, 1280, 720};
constexpr Source camera{SourceKind::Camera, 303, 640, 480};
constexpr std::uint64_t A = 11, B = 22;
FrameMeta frame(const Lease& lease, std::uint64_t seq, std::uint64_t ns,
                PixelFormat format = PixelFormat::BGRA8) {
    return FrameMeta{lease.width, lease.height, format, ns, seq};
}
Lease grant(SourcePolicy& policy, Track track, std::uint64_t session) {
    auto lease = policy.grant(Local, track, session);
    require(lease.has_value(), "explicit grant after local selection");
    return *lease;
}
InputLease grantInput(SourcePolicy& policy, const Lease& lease) {
    auto input = policy.grantInput(Local, lease);
    require(input.has_value(), "explicit local monitor input grant");
    return *input;
}

void defaultDenyAndRemote() {
    SourcePolicy policy;
    const Lease blank{};
    require(!policy.valid(blank), "no default capture");
    require(!policy.takeLatest(blank), "no initial mailbox");
    require(!policy.submitFrame(blank, frame(blank, 0, 0)), "no initial media");
    require(!policy.grant(Local, Screen, A), "local grant needs explicit selection");
    require(!policy.select(Remote, Screen, monitor), "remote source selection denied");
    require(!policy.grant(Remote, Screen, A), "remote grant denied");
    require(!policy.revoke(Remote, Screen), "remote revoke denied");
    require(!policy.select(Local, Camera, monitor), "camera slot cannot capture monitor");
    require(!policy.select(Local, Screen, camera), "screen slot cannot capture camera");
    require(!policy.select(Local, static_cast<Track>(255), window), "invalid track denied");
    require(!policy.select(Local, Screen, Source{static_cast<SourceKind>(255),1,10,10}), "invalid kind denied");
    require(!policy.select(Local, Screen, Source{SourceKind::Monitor,0,10,10}), "zero local identity denied");
    require(!policy.select(Local, Screen, Source{SourceKind::Monitor,1,0,10}), "zero dimension denied");
    require(!policy.select(Local, Screen, Source{SourceKind::Monitor,1,8193,10}), "max width denied");
    require(!policy.select(Local, Screen, Source{SourceKind::Monitor,1,8192,8192}), "max pixel count denied");
    require(policy.select(Local, Screen, monitor), "local monitor selected");
    require(!policy.grant(Local, Screen, 0), "zero viewer session denied");
    require(!policy.grant(Remote, Screen, A), "selection does not authorize remote capture");
    require(!policy.submitFrame(blank, FrameMeta{1920,1080,PixelFormat::BGRA8,1,1}), "selected source grants no frame");
    const auto lease = grant(policy, Screen, A);
    require(policy.valid(lease), "authorized exact monitor");
    require(!policy.grantInput(Remote, lease), "remote request cannot enable monitor input");
    require(!policy.select(Remote, Screen, window), "remote cannot steal selected source");
    require(!policy.grant(Remote, Screen, B), "remote cannot steal active session");
    require(!policy.revoke(Remote, Screen), "remote cannot revoke local grant");
    require(policy.valid(lease), "denied remote requests leave local authorization unchanged");
}

void exactIdentityAndMailbox() {
    SourcePolicy policy;
    require(policy.select(Local, Screen, window), "select window");
    const auto lease = grant(policy, Screen, A);
    require(lease.kind == SourceKind::Window && lease.opaqueId == window.opaqueId, "grant is exact selected source");
    require(!policy.grantInput(Local, lease), "window never admits input");
    require(policy.submitFrame(lease, frame(lease, 0, 0)), "first valid frame");
    auto wrong = lease; wrong.session = B;
    require(!policy.valid(wrong) && !policy.submitFrame(wrong, frame(lease,1,1)), "cross-session denied");
    require(!policy.takeLatest(wrong), "cross-session cannot drain mailbox");
    wrong = lease; wrong.track = Camera;
    require(!policy.valid(wrong) && !policy.submitFrame(wrong,frame(lease,1,1)), "cross-track denied");
    wrong = lease; wrong.kind = SourceKind::Monitor;
    require(!policy.valid(wrong), "cross-kind denied");
    wrong = lease; ++wrong.opaqueId;
    require(!policy.valid(wrong), "cross-source identity denied");
    wrong = lease; ++wrong.generation;
    require(!policy.valid(wrong), "cross-generation denied");
    wrong = lease; ++wrong.width;
    require(!policy.valid(wrong), "cross-geometry denied");
    auto malformed = frame(lease,1,1); malformed.height = 0;
    require(!policy.submitFrame(lease,malformed), "zero frame height denied");
    malformed = frame(lease,1,1); malformed.width = 8192; malformed.height = 8192;
    require(!policy.submitFrame(lease,malformed), "frame pixel limit denied");
    malformed = frame(lease,1,1); malformed.width = 1279;
    require(!policy.submitFrame(lease,malformed), "frame geometry must match lease");
    malformed = frame(lease,1,1); malformed.format = static_cast<PixelFormat>(255);
    require(!policy.submitFrame(lease,malformed), "unknown pixel format denied");
    require(!policy.submitFrame(lease,frame(lease,0,1)), "duplicate sequence denied");
    require(policy.submitFrame(lease,frame(lease,1,1,PixelFormat::NV12)), "even NV12 frame");
    require(policy.submitFrame(lease,frame(lease,2,1,PixelFormat::RGBA8)), "new sequence same coarse timestamp");
    require(!policy.submitFrame(lease,frame(lease,3,0)), "backwards timestamp denied");
    require(!policy.submitFrame(lease,frame(lease,1,2)), "out-of-order sequence denied");
    auto latest = policy.takeLatest(lease);
    require(latest && latest->sequence == 2 && latest->timestampNs == 1 &&
            latest->format == PixelFormat::RGBA8 && latest->width == window.width, "only newest matching metadata available");
    require(!policy.takeLatest(lease), "bounded mailbox drains once");
    require(!policy.submitFrame(lease,frame(lease,2,2)), "consuming frame does not reset freshness");
    for (std::uint64_t i=3;i<10003;++i)
        require(policy.submitFrame(lease,frame(lease,i,i)), "bounded latest replace");
    latest = policy.takeLatest(lease);
    require(latest && latest->sequence == 10002 && !policy.takeLatest(lease), "burst retains one metadata frame");

    require(policy.select(Local, Screen, Source{SourceKind::Window,333,1279,719}), "odd exact RGB source allowed");
    auto odd = grant(policy,Screen,A);
    require(!policy.submitFrame(odd,frame(odd,0,0,PixelFormat::NV12)), "odd NV12 rejected");
    require(policy.submitFrame(odd,frame(odd,0,0,PixelFormat::BGRA8)), "odd BGRA valid");
}

void lifecycleAndSeparateCamera() {
    SourcePolicy policy;
    require(policy.select(Local, Screen, window), "window selection");
    require(policy.select(Local, Camera, camera), "camera selection separate");
    auto screen = grant(policy,Screen,A);
    auto cam = grant(policy,Camera,B);
    require(!policy.grantInput(Local,cam), "camera cannot grant input");
    require(policy.submitFrame(screen,frame(screen,0,0)), "screen frame");
    require(policy.submitFrame(cam,frame(cam,0,0)), "camera frame separate");
    require(policy.sourceLost(Screen,screen), "current window loss revokes selection");
    require(!policy.valid(screen) && !policy.takeLatest(screen), "lost window mailbox revoked");
    require(!policy.grant(Local,Screen,A), "window loss never defaults to monitor or camera");
    require(policy.valid(cam) && policy.takeLatest(cam).has_value(), "camera unaffected by window loss");
    require(policy.select(Local,Screen,window), "owner explicitly selects re-created native ID");
    auto recreated = grant(policy,Screen,A);
    require(recreated.generation != screen.generation, "reused ID has fresh epoch");
    require(!policy.sourceLost(Screen,screen), "late source lost ignored");
    require(!policy.resize(Screen,screen,800,600), "late resize ignored");
    require(policy.valid(recreated), "old backend callback can't stop new source");
    require(policy.submitFrame(recreated,frame(recreated,0,0)), "new source frame initial sequence");
    require(policy.resize(Screen,recreated,window.width,window.height), "same geometry no-op");
    require(policy.valid(recreated), "same resize no capture churn");
    require(!policy.resize(Screen,recreated,0,720), "invalid resize refused");
    require(policy.resize(Screen,recreated,800,600), "true resize revokes pending lease");
    require(!policy.valid(recreated) && !policy.takeLatest(recreated), "resize invalidates queued frame");
    auto resized = grant(policy,Screen,A);
    require(resized.opaqueId == window.opaqueId && resized.width == 800 && resized.height == 600, "explicit resize regrant retains exact source");
    require(!policy.submitFrame(resized,frame(recreated,1,1)), "stale geometry frame rejected");
    require(policy.submitFrame(resized,frame(resized,1,1)), "fresh geometry frame accepted");
    require(policy.disconnect(resized), "disconnect exact old association lease");
    require(!policy.valid(resized) && !policy.takeLatest(resized), "disconnect clears exact association");
    require(policy.valid(cam), "other viewer camera untouched by disconnect");
    const auto reusedSession = grant(policy,Screen,A);
    require(reusedSession.generation != resized.generation && !policy.valid(resized), "session ID reuse cannot restore old capture");
    require(!policy.disconnect(resized) && policy.valid(reusedSession), "late disconnect of reused ID cannot revoke new lease");
    require(policy.revoke(Local,Camera), "camera revoke local only");
    require(!policy.valid(cam) && policy.valid(reusedSession), "camera revoke leaves screen");
}

void controlEpochAndSourceChanges() {
    SourcePolicy policy;
    require(policy.select(Local,Screen,monitor), "monitor selection");
    auto screen = grant(policy,Screen,A);
    require(!policy.inputAllowed(InputLease{screen,1}), "capture alone grants no control");
    auto input = grantInput(policy,screen);
    require(policy.inputAllowed(input), "explicit monitor control");
    auto altered = input; ++altered.capture.session;
    require(!policy.inputAllowed(altered), "input cannot migrate viewer");
    altered = input; altered.capture.kind = SourceKind::Window;
    require(!policy.inputAllowed(altered), "input cannot migrate source kind");
    altered = input; ++altered.inputEpoch;
    require(!policy.inputAllowed(altered), "input token exact generation");
    require(!policy.revokeInput(Remote,input) && policy.inputAllowed(input), "remote cannot modify input grant");
    require(policy.revokeInput(Local,input), "separate control revoke");
    require(policy.valid(screen) && !policy.inputAllowed(input), "capture survives input-only revoke");
    auto newInput = grantInput(policy,screen);
    require(newInput.inputEpoch != input.inputEpoch && !policy.inputAllowed(input), "stale input remains denied after same capture regrant");
    require(!policy.revokeInput(Local,input) && policy.inputAllowed(newInput), "stale input revoke cannot affect new grant");
    require(policy.submitFrame(screen,frame(screen,0,0)), "monitor frame");
    auto replacement = grant(policy,Screen,B);
    require(!policy.valid(screen) && !policy.takeLatest(screen) && !policy.inputAllowed(newInput), "local viewer replacement clears old media/control");
    auto newControl = grantInput(policy,replacement);
    require(policy.inputAllowed(newControl), "replacement gets separate explicit control");
    require(policy.select(Local,Screen,monitor), "same source reselect still new decision");
    require(!policy.valid(replacement) && !policy.inputAllowed(newControl), "same source selection revokes prior authority");
    auto again = grant(policy,Screen,B);
    auto againInput = grantInput(policy,again);
    require(policy.resize(Screen,again,800,600), "monitor resize invalidates control");
    require(!policy.inputAllowed(againInput), "old geometry input denied");
    auto resized = grant(policy,Screen,B);
    auto resizedInput = grantInput(policy,resized);
    require(policy.select(Local,Screen,window), "explicit window selection replaces monitor");
    auto win = grant(policy,Screen,B);
    require(!policy.inputAllowed(resizedInput) && !policy.grantInput(Local,win), "window cannot inherit monitor control");
}

void deterministicLateProducer() {
    SourcePolicy policy;
    require(policy.select(Local,Screen,window), "producer source selected");
    auto old = grant(policy,Screen,A);
    std::promise<void> started, proceed;
    auto ready = started.get_future();
    auto gate = proceed.get_future();
    bool submitted = true, lossAccepted = true;
    std::thread producer([&]{
        started.set_value();
        gate.wait(); // The first capture frame arrives after local revoke.
        submitted = policy.submitFrame(old,frame(old,1,10));
        lossAccepted = policy.sourceLost(Screen,old);
    });
    ready.wait();
    require(policy.revoke(Local,Screen), "revoke while backend has old frame pending");
    auto current = grant(policy,Screen,A);
    require(policy.submitFrame(current,frame(current,0,0)), "new lease publishes first valid metadata");
    proceed.set_value();
    producer.join();
    require(!submitted && !lossAccepted, "late producer and late source loss denied after regrant");
    auto got = policy.takeLatest(current);
    require(got && got->sequence == 0 && policy.valid(current), "late callbacks did not drain/stop new lease");
    // A snapshot taken before revoke is not a lasting publish authorization.
    require(policy.submitFrame(current,frame(current,1,2)), "produce next metadata");
    auto taken = policy.takeLatest(current);
    require(taken.has_value(), "consumer snapshot");
    policy.revoke(Local,Screen);
    require(!policy.valid(current), "consumer revalidation after revoke fails");
}

} // namespace

int main() {
    static_assert(SourcePolicy::MaxTracks == 2);
    static_assert(std::is_trivially_copyable_v<FrameMeta>, "metadata, no payload/device identity");
    defaultDenyAndRemote();
    exactIdentityAndMailbox();
    lifecycleAndSeparateCamera();
    controlEpochAndSourceChanges();
    deterministicLateProducer();
    std::cout << "Studio capture-source policy: PASS (default deny, exact leases, stale callbacks, bounded latest metadata, separate camera and input epochs)\n";
}
