#pragma once

/* C interface to the Gist Rust core (core/src/lib.rs).
 *
 * Commands are a method name plus JSON parameters; the reply is JSON:
 *   {"ok":true,"result":...} or {"ok":false,"error":"..."}
 * Background work (sync, IDLE, send, AI, OAuth) reports through the event
 * callback, which is invoked from worker threads with a JSON object that
 * always has an "event" field. */

#ifdef __cplusplus
extern "C" {
#endif

typedef struct GistEngine GistEngine;
typedef void (*EventCallback)(const char *event_json);

GistEngine *gist_core_new(const char *db_path);
void gist_core_free(GistEngine *engine);
void gist_core_set_callback(GistEngine *engine, EventCallback callback);

/* Returns a string to release with gist_core_free_string. */
char *gist_core_call(GistEngine *engine, const char *method, const char *params_json);
void gist_core_free_string(char *s);

#ifdef __cplusplus
}
#endif
