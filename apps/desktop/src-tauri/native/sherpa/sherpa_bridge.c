#include "c-api.h"
#include <stdlib.h>
#include <string.h>

typedef struct {
  const SherpaOnnxKeywordSpotter *kws;
  const SherpaOnnxOnlineStream *stream;
} XjKwsHandle;

void *xj_kws_create(const char *tokens, const char *encoder,
                    const char *decoder, const char *joiner,
                    const char *keywords_file, int num_threads,
                    float keywords_score, float keywords_threshold) {
  SherpaOnnxKeywordSpotterConfig cfg;
  memset(&cfg, 0, sizeof(cfg));
  cfg.feat_config.sample_rate = 16000;
  cfg.feat_config.feature_dim = 80;
  cfg.model_config.transducer.encoder = encoder;
  cfg.model_config.transducer.decoder = decoder;
  cfg.model_config.transducer.joiner = joiner;
  cfg.model_config.tokens = tokens;
  cfg.model_config.num_threads = num_threads > 0 ? num_threads : 2;
  cfg.model_config.provider = "cpu";
  cfg.model_config.debug = 0;
  cfg.max_active_paths = 4;
  cfg.num_trailing_blanks = 1;
  cfg.keywords_score = keywords_score;
  cfg.keywords_threshold = keywords_threshold;
  cfg.keywords_file = keywords_file;

  const SherpaOnnxKeywordSpotter *kws = SherpaOnnxCreateKeywordSpotter(&cfg);
  if (!kws) return NULL;
  const SherpaOnnxOnlineStream *stream = SherpaOnnxCreateKeywordStream(kws);
  if (!stream) {
    SherpaOnnxDestroyKeywordSpotter(kws);
    return NULL;
  }
  XjKwsHandle *h = (XjKwsHandle *)malloc(sizeof(XjKwsHandle));
  if (!h) {
    SherpaOnnxDestroyOnlineStream(stream);
    SherpaOnnxDestroyKeywordSpotter(kws);
    return NULL;
  }
  h->kws = kws;
  h->stream = stream;
  return h;
}

int xj_kws_feed(void *handle, const float *samples, int n, char *out_buf,
                int out_cap) {
  if (!handle || !samples || n <= 0) return 0;
  XjKwsHandle *h = (XjKwsHandle *)handle;
  SherpaOnnxOnlineStreamAcceptWaveform(h->stream, 16000, samples, n);
  while (SherpaOnnxIsKeywordStreamReady(h->kws, h->stream)) {
    SherpaOnnxDecodeKeywordStream(h->kws, h->stream);
  }
  const SherpaOnnxKeywordResult *res =
      SherpaOnnxGetKeywordResult(h->kws, h->stream);
  int hit = 0;
  if (res && res->keyword && res->keyword[0] != '\0') {
    hit = 1;
    if (out_buf && out_cap > 0) {
      strncpy(out_buf, res->keyword, (size_t)(out_cap - 1));
      out_buf[out_cap - 1] = '\0';
    }
  }
  if (res) {
    SherpaOnnxDestroyKeywordResult(res);
  }
  return hit;
}

void xj_kws_reset(void *handle) {
  if (!handle) return;
  XjKwsHandle *h = (XjKwsHandle *)handle;
  SherpaOnnxResetKeywordStream(h->kws, h->stream);
}

void xj_kws_destroy(void *handle) {
  if (!handle) return;
  XjKwsHandle *h = (XjKwsHandle *)handle;
  if (h->stream) SherpaOnnxDestroyOnlineStream(h->stream);
  if (h->kws) SherpaOnnxDestroyKeywordSpotter(h->kws);
  free(h);
}

void *xj_asr_create(const char *tokens, const char *model, int num_threads) {
  SherpaOnnxOfflineRecognizerConfig cfg;
  memset(&cfg, 0, sizeof(cfg));
  cfg.feat_config.sample_rate = 16000;
  cfg.feat_config.feature_dim = 80;
  cfg.model_config.sense_voice.model = model;
  cfg.model_config.sense_voice.language = "auto";
  cfg.model_config.sense_voice.use_itn = 1;
  cfg.model_config.tokens = tokens;
  cfg.model_config.num_threads = num_threads > 0 ? num_threads : 2;
  cfg.model_config.provider = "cpu";
  cfg.model_config.debug = 0;
  cfg.decoding_method = "greedy_search";
  cfg.max_active_paths = 4;

  const SherpaOnnxOfflineRecognizer *rec =
      SherpaOnnxCreateOfflineRecognizer(&cfg);
  return (void *)rec;
}

int xj_asr_decode(void *handle, const float *samples, int n, char *out_buf,
                  int out_cap) {
  if (!handle || !samples || n <= 0 || !out_buf || out_cap <= 0) return 0;
  const SherpaOnnxOfflineRecognizer *rec =
      (const SherpaOnnxOfflineRecognizer *)handle;
  const SherpaOnnxOfflineStream *s = SherpaOnnxCreateOfflineStream(rec);
  if (!s) return 0;
  SherpaOnnxAcceptWaveformOffline(s, 16000, samples, n);
  SherpaOnnxDecodeOfflineStream(rec, s);
  const SherpaOnnxOfflineRecognizerResult *res =
      SherpaOnnxGetOfflineStreamResult(s);
  int ok = 0;
  if (res && res->text && res->text[0] != '\0') {
    strncpy(out_buf, res->text, (size_t)(out_cap - 1));
    out_buf[out_cap - 1] = '\0';
    ok = 1;
  }
  if (res) SherpaOnnxDestroyOfflineRecognizerResult(res);
  SherpaOnnxDestroyOfflineStream(s);
  return ok;
}

void xj_asr_destroy(void *handle) {
  if (!handle) return;
  SherpaOnnxDestroyOfflineRecognizer(
      (const SherpaOnnxOfflineRecognizer *)handle);
}

typedef struct {
  const SherpaOnnxVoiceActivityDetector *vad;
  float pending[512];
  int pending_len;
} XjVadHandle;

void *xj_vad_create(const char *model, float threshold, int num_threads) {
  if (!model || model[0] == '\0') return NULL;
  SherpaOnnxVadModelConfig cfg;
  memset(&cfg, 0, sizeof(cfg));
  cfg.silero_vad.model = model;
  cfg.silero_vad.threshold = threshold > 0.0f ? threshold : 0.35f;
  cfg.silero_vad.min_silence_duration = 0.35f;
  cfg.silero_vad.min_speech_duration = 0.15f;
  cfg.silero_vad.max_speech_duration = 15.0f;
  cfg.silero_vad.window_size = 512;
  cfg.sample_rate = 16000;
  cfg.num_threads = num_threads > 0 ? num_threads : 1;
  cfg.provider = "cpu";
  cfg.debug = 0;

  const SherpaOnnxVoiceActivityDetector *vad =
      SherpaOnnxCreateVoiceActivityDetector(&cfg, 20.0f);
  if (!vad) return NULL;
  XjVadHandle *h = (XjVadHandle *)malloc(sizeof(XjVadHandle));
  if (!h) {
    SherpaOnnxDestroyVoiceActivityDetector(vad);
    return NULL;
  }
  h->vad = vad;
  h->pending_len = 0;
  return h;
}

int xj_vad_feed(void *handle, const float *samples, int n) {
  if (!handle || !samples || n <= 0) return 0;
  XjVadHandle *h = (XjVadHandle *)handle;
  int detected = 0;
  int idx = 0;
  while (idx < n) {
    int need = 512 - h->pending_len;
    int take = (n - idx) < need ? (n - idx) : need;
    memcpy(h->pending + h->pending_len, samples + idx, (size_t)take * sizeof(float));
    h->pending_len += take;
    idx += take;
    if (h->pending_len == 512) {
      SherpaOnnxVoiceActivityDetectorAcceptWaveform(h->vad, h->pending, 512);
      if (SherpaOnnxVoiceActivityDetectorDetected(h->vad)) {
        detected = 1;
      }
      if (!SherpaOnnxVoiceActivityDetectorEmpty(h->vad)) {
        SherpaOnnxVoiceActivityDetectorClear(h->vad);
      }
      h->pending_len = 0;
    }
  }
  return detected;
}

void xj_vad_reset(void *handle) {
  if (!handle) return;
  XjVadHandle *h = (XjVadHandle *)handle;
  h->pending_len = 0;
  SherpaOnnxVoiceActivityDetectorReset(h->vad);
}

void xj_vad_destroy(void *handle) {
  if (!handle) return;
  XjVadHandle *h = (XjVadHandle *)handle;
  if (h->vad) SherpaOnnxDestroyVoiceActivityDetector(h->vad);
  free(h);
}
