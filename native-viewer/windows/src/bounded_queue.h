// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#pragma once

#include <chrono>
#include <condition_variable>
#include <cstddef>
#include <cstdint>
#include <deque>
#include <mutex>
#include <optional>
#include <utility>

namespace tailremote::viewer {

enum class QueueOverflowPolicy {
    DropOldest,
    DropNewest,
};

struct BoundedQueueStats {
    size_t capacity = 0;
    size_t current_depth = 0;
    size_t peak_depth = 0;
    uint64_t pushed_count = 0;
    uint64_t popped_count = 0;
    uint64_t dropped_count = 0;
};

template <typename T>
class BoundedQueue {
public:
    explicit BoundedQueue(size_t capacity, QueueOverflowPolicy policy = QueueOverflowPolicy::DropOldest)
        : capacity_(capacity == 0 ? 1 : capacity), policy_(policy) {}

    void Reset(size_t new_capacity, QueueOverflowPolicy policy) {
        std::lock_guard<std::mutex> lock(mutex_);
        queue_.clear();
        capacity_ = (new_capacity == 0 ? 1 : new_capacity);
        policy_ = policy;
        closed_ = false;
        peak_depth_ = 0;
        pushed_count_ = 0;
        popped_count_ = 0;
        dropped_count_ = 0;
    }

    // Returns true if the item was enqueued (even if an older item was evicted under DropOldest).
    // Returns false if closed or rejected under DropNewest.
    // `evicted_oldest` is set to true when DropOldest evicted an older item.
    bool Push(T item, bool* evicted_oldest = nullptr) {
        if (evicted_oldest) {
            *evicted_oldest = false;
        }
        {
            std::lock_guard<std::mutex> lock(mutex_);
            if (closed_) {
                return false;
            }
            if (queue_.size() >= capacity_) {
                ++dropped_count_;
                if (policy_ == QueueOverflowPolicy::DropNewest) {
                    return false;
                }
                queue_.pop_front();
                if (evicted_oldest) {
                    *evicted_oldest = true;
                }
            }
            queue_.push_back(std::move(item));
            ++pushed_count_;
            if (queue_.size() > peak_depth_) {
                peak_depth_ = queue_.size();
            }
        }
        cv_.notify_one();
        return true;
    }

    // Waits up to timeout_ms for an item; returns std::nullopt on timeout or shutdown.
    std::optional<T> PopWait(uint32_t timeout_ms) {
        std::unique_lock<std::mutex> lock(mutex_);
        const bool ready = cv_.wait_for(
            lock,
            std::chrono::milliseconds(timeout_ms),
            [this] { return closed_ || !queue_.empty(); });
        if (!ready || queue_.empty()) {
            return std::nullopt;
        }
        T item = std::move(queue_.front());
        queue_.pop_front();
        ++popped_count_;
        return item;
    }

    std::optional<T> TryPop() {
        std::lock_guard<std::mutex> lock(mutex_);
        if (queue_.empty()) {
            return std::nullopt;
        }
        T item = std::move(queue_.front());
        queue_.pop_front();
        ++popped_count_;
        return item;
    }

    void Clear() {
        std::lock_guard<std::mutex> lock(mutex_);
        queue_.clear();
    }

    void Shutdown() {
        {
            std::lock_guard<std::mutex> lock(mutex_);
            closed_ = true;
        }
        cv_.notify_all();
    }

    BoundedQueueStats Stats() const {
        std::lock_guard<std::mutex> lock(mutex_);
        BoundedQueueStats stats;
        stats.capacity = capacity_;
        stats.current_depth = queue_.size();
        stats.peak_depth = peak_depth_;
        stats.pushed_count = pushed_count_;
        stats.popped_count = popped_count_;
        stats.dropped_count = dropped_count_;
        return stats;
    }

private:
    mutable std::mutex mutex_;
    std::condition_variable cv_;
    std::deque<T> queue_;
    size_t capacity_ = 1;
    QueueOverflowPolicy policy_ = QueueOverflowPolicy::DropOldest;
    bool closed_ = false;
    size_t peak_depth_ = 0;
    uint64_t pushed_count_ = 0;
    uint64_t popped_count_ = 0;
    uint64_t dropped_count_ = 0;
};

}  // namespace tailremote::viewer
