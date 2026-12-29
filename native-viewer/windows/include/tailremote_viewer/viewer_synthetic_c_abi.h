/*
 * TailRemote Native Windows Viewer — Optional Synthetic Test Generator C Helpers
 * Licensed under GNU AGPL-3.0 (see repository root LICENSE).
 *
 * Kept strictly separate from viewer_c_abi.h so production FFI consumers only
 * bind the viewer runtime ABI. Used by pure-C and Rust FFI smoke harnesses to
 * synthesize deterministic H.264 Annex-B I_PCM frames and stereo PCM packets.
 */

#ifndef TAILREMOTE_VIEWER_SYNTHETIC_C_ABI_H
#define TAILREMOTE_VIEWER_SYNTHETIC_C_ABI_H

#include "viewer_c_abi.h"

#ifdef __cplusplus
extern "C" {
#endif

/*
 * Synthesizes one deterministic H.264 Constrained Baseline I_PCM Annex-B access
 * unit (SPS + PPS + IDR) for a width x height (multiples of 16) test pattern.
 *
 * Call with out_buf == NULL to query required buffer size in *out_size.
 * Returns TRV_STATUS_OK on success, TRV_STATUS_INVALID_ARGUMENT if out_buf is
 * too small (with required size written to *out_size).
 */
TRV_API int32_t TRV_CALL trv_synth_generate_h264_ipcm_au(
    uint32_t width,
    uint32_t height,
    uint32_t frame_index,
    uint8_t* out_buf,
    size_t out_capacity,
    size_t* out_size);

/*
 * Synthesizes one deterministic stereo PCM packet (440 Hz L / 554.37 Hz R at
 * -18 dBFS) for 44.1/48 kHz, 16-bit or 24-bit sample formats.
 *
 * Call with out_buf == NULL to query required buffer size in *out_size.
 */
TRV_API int32_t TRV_CALL trv_synth_generate_audio_pcm(
    uint32_t sample_rate,
    uint32_t sample_format,
    uint64_t start_frame_index,
    uint32_t frame_count,
    uint64_t total_stream_frames,
    uint8_t* out_buf,
    size_t out_capacity,
    size_t* out_size);

#ifdef __cplusplus
}
#endif

#endif /* TAILREMOTE_VIEWER_SYNTHETIC_C_ABI_H */
