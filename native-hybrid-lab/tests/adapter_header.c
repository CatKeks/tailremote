#include "studio_transport_adapter_v1.h"
_Static_assert(sizeof(TRTA_SessionMetaV1)==96,"session layout");
_Static_assert(sizeof(TRTA_AudioMetaV1)==72,"audio layout");
_Static_assert(sizeof(TRTA_VideoMetaV1)==72,"video layout");
_Static_assert(sizeof(TRTA_CallbacksV1)==56,"x64 callback layout");
_Static_assert(sizeof(TRTA_StatusMetaV1)==40,"status layout");
_Static_assert(offsetof(TRTA_AudioMetaV1,sample_position)==32,"audio position offset");
_Static_assert(offsetof(TRTA_AudioMetaV1,pts_us)==40,"audio PTS offset");
_Static_assert(offsetof(TRTA_VideoMetaV1,pts_us)==32,"video PTS offset");
int main(void) {
 return trta_adapter_abi_version()==TRTA_ABI_VERSION &&
 trta_session_meta_size()==sizeof(TRTA_SessionMetaV1) &&
 trta_audio_meta_size()==sizeof(TRTA_AudioMetaV1) &&
 trta_video_meta_size()==sizeof(TRTA_VideoMetaV1) &&
 trta_status_meta_size()==sizeof(TRTA_StatusMetaV1) &&
 trta_callbacks_size()==sizeof(TRTA_CallbacksV1) ? 0 : 1;
}
