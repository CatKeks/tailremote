/* SPDX-License-Identifier: AGPL-3.0-or-later
 * Native transport callback metadata v1.0; NOT a replacement for viewer_c_abi.h.
 * Pointers/data are valid ONLY until callback returns. Copy synchronously.
 * The caller owning user_data must keep it valid until transport dispatch
 * worker is stopped/joined. Callbacks run on the adapter worker, not UI/RT.
 * Must not block or unwind/re-enter lifecycle methods.
 */
#ifndef STUDIO_TRANSPORT_ADAPTER_V1_H
#define STUDIO_TRANSPORT_ADAPTER_V1_H
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
#define TRTA_ABI_VERSION 0x00010000u
#define TRTA_PCM_S16LE 1u
#define TRTA_H264_ANNEXB 1u
#define TRTA_AUDIO_FLAG_DISCONTINUITY 1u
#define TRTA_VIDEO_FLAG_KEYFRAME 1u
#define TRTA_VIDEO_FLAG_DISCONTINUITY 2u
#define TRTA_QUALITY_DIRECT 0u
#define TRTA_QUALITY_FEC_EXACT 1u
#define TRTA_QUALITY_DECODED_OPUS 2u
#define TRTA_QUALITY_OPUS_PLC 3u
#define TRTA_QUALITY_FADE 4u
#define TRTA_QUALITY_MUTED 5u
#define TRTA_ROOM_PCM 1u
#define TRTA_ROOM_OPUS 2u
#define TRTA_ROOM_HYBRID 3u
#define TRTA_ACTUAL_PCM 1u
#define TRTA_ACTUAL_OPUS 2u
#define TRTA_ACTUAL_PROBE 3u
#define TRTA_REASON_POLICY 1u
#define TRTA_REASON_CONGESTION 2u
#define TRTA_REASON_PROBE 3u
#define TRTA_REASON_RECOVERED 4u
/* Same return conventions as the viewer submission ABI:
 * 0 accepted, 1 accepted but oldest evicted, -4 backpressure, other rejected. */
typedef struct TRTA_SessionMetaV1 {
 uint32_t struct_size, abi_version;
 uint64_t generation, epoch;
 uint32_t sample_rate;
 uint16_t channels,sample_format;
 uint32_t video_codec,width,height,fps_num,fps_den;
 uint32_t requested_room_mode,initial_actual_mode,initial_reason,allow_fallback,music_authorized,talkback_authorized;
 uint64_t total_audio_frames,total_video_frames;
} TRTA_SessionMetaV1;
typedef struct TRTA_AudioMetaV1 {
 uint32_t struct_size,flags;
 uint64_t generation,epoch,sequence,sample_position;
 int64_t pts_us;
 uint64_t capture_mono_us;
 uint32_t frame_count,sample_rate;
 uint16_t channels,sample_format;
 uint32_t quality;
} TRTA_AudioMetaV1;
typedef struct TRTA_VideoMetaV1 {
 uint32_t struct_size,flags;
 uint64_t generation,epoch,sequence;
 int64_t pts_us,dts_us;
 uint64_t capture_mono_us;
 uint32_t width,height,codec,reserved;
} TRTA_VideoMetaV1;
typedef struct TRTA_StatusMetaV1 {
 uint32_t struct_size,requested_room_mode,actual_mode,reason,pcm_level,reserved;
 uint64_t generation,epoch;
} TRTA_StatusMetaV1;
typedef struct TRTA_CallbacksV1 {
 uint32_t struct_size,abi_version;
 void* user_data;
 int32_t (*begin)(void*,const TRTA_SessionMetaV1*);
 int32_t (*audio)(void*,const TRTA_AudioMetaV1*,const uint8_t*,size_t);
 int32_t (*video)(void*,const TRTA_VideoMetaV1*,const uint8_t*,size_t);
 int32_t (*status)(void*,const TRTA_StatusMetaV1*);
 int32_t (*end)(void*,const TRTA_SessionMetaV1*,uint32_t);
} TRTA_CallbacksV1;
uint32_t trta_adapter_abi_version(void);
size_t trta_session_meta_size(void);
size_t trta_audio_meta_size(void);
size_t trta_video_meta_size(void);
size_t trta_status_meta_size(void);
size_t trta_callbacks_size(void);
#ifdef __cplusplus
}
#endif
#endif
