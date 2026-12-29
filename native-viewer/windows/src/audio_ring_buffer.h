// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Bounded stereo float32 ring buffer with explicit overflow and underrun accounting.

#pragma once

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <vector>

namespace tailremote::viewer {

struct AudioRingStats {
    size_t capacity_frames = 0;
    size_t buffered_frames = 0;
    size_t peak_frames = 0;
    uint64_t written_frames = 0;
    uint64_t read_frames = 0;
    uint64_t dropped_overflow_frames = 0;
    uint64_t underrun_events = 0;
    uint64_t underrun_frames = 0;
};

class StereoAudioRingBuffer {
public:
    explicit StereoAudioRingBuffer(size_t capacity_frames = 4800) {
        Reset(capacity_frames, 0);
    }

    void Reset(size_t capacity_frames, size_t prebuffer_frames) {
        std::lock_guard<std::mutex> lock(mutex_);
        capacity_frames_ = std::max<size_t>(capacity_frames, 256);
        prebuffer_frames_ = std::min(prebuffer_frames, capacity_frames_ / 2);
        primed_ = (prebuffer_frames_ == 0);
        buffer_.assign(capacity_frames_ * 2u, 0.0f);
        read_pos_ = 0;
        write_pos_ = 0;
        buffered_frames_ = 0;
        peak_frames_ = 0;
        written_frames_ = 0;
        read_frames_ = 0;
        dropped_overflow_frames_ = 0;
        underrun_events_ = 0;
        underrun_frames_ = 0;
    }

    // Writes interleaved stereo float32 frames. If the ring is full, drops oldest
    // buffered frames so latency stays strictly bounded.
    size_t WriteFrames(const float* stereo_frames, size_t frame_count) {
        if (!stereo_frames || frame_count == 0) {
            return 0;
        }
        std::lock_guard<std::mutex> lock(mutex_);

        if (frame_count >= capacity_frames_) {
            const size_t skip = frame_count - capacity_frames_;
            dropped_overflow_frames_ += buffered_frames_ + skip;
            stereo_frames += skip * 2u;
            frame_count = capacity_frames_;
            read_pos_ = 0;
            write_pos_ = 0;
            buffered_frames_ = 0;
        } else if (buffered_frames_ + frame_count > capacity_frames_) {
            const size_t evict = (buffered_frames_ + frame_count) - capacity_frames_;
            read_pos_ = (read_pos_ + evict) % capacity_frames_;
            buffered_frames_ -= evict;
            dropped_overflow_frames_ += evict;
        }

        const size_t first_chunk = std::min(frame_count, capacity_frames_ - write_pos_);
        std::memcpy(&buffer_[write_pos_ * 2u], stereo_frames, first_chunk * 2u * sizeof(float));
        const size_t second_chunk = frame_count - first_chunk;
        if (second_chunk > 0) {
            std::memcpy(&buffer_[0], stereo_frames + first_chunk * 2u, second_chunk * 2u * sizeof(float));
        }
        write_pos_ = (write_pos_ + frame_count) % capacity_frames_;
        buffered_frames_ += frame_count;
        written_frames_ += frame_count;
        if (buffered_frames_ > peak_frames_) {
            peak_frames_ = buffered_frames_;
        }
        if (!primed_ && buffered_frames_ >= prebuffer_frames_) {
            primed_ = true;
        }
        return frame_count;
    }

    // Reads exactly `frame_count` interleaved stereo float32 frames into `dst_stereo`.
    // Zero-fills missing tail frames on underrun.
    // Returns the number of real (non-silent) frames supplied; sets `was_underrun`
    // only after initial prebuffer priming has occurred.
    size_t ReadFrames(float* dst_stereo, size_t frame_count, bool* was_underrun = nullptr) {
        if (was_underrun) {
            *was_underrun = false;
        }
        if (!dst_stereo || frame_count == 0) {
            return 0;
        }
        std::lock_guard<std::mutex> lock(mutex_);

        if (!primed_) {
            std::memset(dst_stereo, 0, frame_count * 2u * sizeof(float));
            return 0;
        }

        const size_t to_read = std::min(frame_count, buffered_frames_);
        if (to_read > 0) {
            const size_t first_chunk = std::min(to_read, capacity_frames_ - read_pos_);
            std::memcpy(dst_stereo, &buffer_[read_pos_ * 2u], first_chunk * 2u * sizeof(float));
            const size_t second_chunk = to_read - first_chunk;
            if (second_chunk > 0) {
                std::memcpy(dst_stereo + first_chunk * 2u, &buffer_[0], second_chunk * 2u * sizeof(float));
            }
            read_pos_ = (read_pos_ + to_read) % capacity_frames_;
            buffered_frames_ -= to_read;
            read_frames_ += to_read;
        }

        if (to_read < frame_count) {
            const size_t missing = frame_count - to_read;
            std::memset(dst_stereo + to_read * 2u, 0, missing * 2u * sizeof(float));
            ++underrun_events_;
            underrun_frames_ += missing;
            if (was_underrun) {
                *was_underrun = true;
            }
        }
        return to_read;
    }

    AudioRingStats Stats() const {
        std::lock_guard<std::mutex> lock(mutex_);
        AudioRingStats st;
        st.capacity_frames = capacity_frames_;
        st.buffered_frames = buffered_frames_;
        st.peak_frames = peak_frames_;
        st.written_frames = written_frames_;
        st.read_frames = read_frames_;
        st.dropped_overflow_frames = dropped_overflow_frames_;
        st.underrun_events = underrun_events_;
        st.underrun_frames = underrun_frames_;
        return st;
    }

private:
    mutable std::mutex mutex_;
    std::vector<float> buffer_;
    size_t capacity_frames_ = 0;
    size_t prebuffer_frames_ = 0;
    bool primed_ = true;
    size_t read_pos_ = 0;
    size_t write_pos_ = 0;
    size_t buffered_frames_ = 0;
    size_t peak_frames_ = 0;
    uint64_t written_frames_ = 0;
    uint64_t read_frames_ = 0;
    uint64_t dropped_overflow_frames_ = 0;
    uint64_t underrun_events_ = 0;
    uint64_t underrun_frames_ = 0;
};

}  // namespace tailremote::viewer
