// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#pragma once

#include "tailremote_viewer/transport_api.h"

#include <cstdint>
#include <mutex>
#include <string>
#include <vector>

namespace tailremote::viewer {

class LatencyRecorder {
public:
    explicit LatencyRecorder(size_t max_window = 4096) : max_window_(max_window) {}

    void Reset();
    void Record(double value_us);
    LatencyStatsUs Compute() const;

private:
    size_t max_window_ = 4096;
    uint64_t total_samples_ = 0;
    double sum_us_ = 0.0;
    double min_us_ = 0.0;
    double max_us_ = 0.0;
    std::vector<double> ring_;
    size_t write_pos_ = 0;
};

class SignedDeltaRecorder {
public:
    void Reset();
    void Record(double delta_us);
    SignedDeltaStatsUs Compute() const;

private:
    uint64_t count_ = 0;
    double sum_us_ = 0.0;
    double min_us_ = 0.0;
    double max_us_ = 0.0;
};

class ViewerMetricsCollector {
public:
    void Reset();

    void RecordDecodeDurationUs(double duration_us);
    void RecordRenderDurationUs(double duration_us);
    void RecordAudioCallbackIntervalUs(double interval_us);
    void RecordAvClockDeltaUs(double delta_us);

    LatencyStatsUs DecodeStats() const;
    LatencyStatsUs RenderStats() const;
    LatencyStatsUs AudioCallbackStats() const;
    SignedDeltaStatsUs AvDeltaStats() const;

private:
    mutable std::mutex mutex_;
    LatencyRecorder decode_{4096};
    LatencyRecorder render_{4096};
    LatencyRecorder audio_callback_{4096};
    SignedDeltaRecorder av_delta_;
};

std::string FormatMetricsHuman(const ViewerMetricsSnapshot& snapshot);
std::string FormatMetricsJson(const ViewerMetricsSnapshot& snapshot);

}  // namespace tailremote::viewer
