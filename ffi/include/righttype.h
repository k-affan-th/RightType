/* RightType C API (hand-written; keep in step with ffi/src/lib.rs). */
#ifndef RIGHTTYPE_H
#define RIGHTTYPE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum {
    RT_OK = 0,
    RT_ERR_NULL = 1,  /* a required pointer was NULL */
    RT_ERR_UTF8 = 2,  /* input was not valid UTF-8 */
    RT_ERR_ARG = 3,   /* e.g. more than one character, unknown mode */
    RT_ERR_PANIC = 4  /* an internal error was caught; engine state is unreliable */
};

enum { RT_MODE_AUTO = 0, RT_MODE_SUGGEST = 1, RT_MODE_MANUAL = 2 };
enum { RT_LAYOUT_US = 0, RT_LAYOUT_THAI = 1 };

typedef struct RtEngine RtEngine;

/* Delete `backspaces` characters before the caret, type `text`, and when
 * `consumed` swallow the original key. */
typedef struct {
    uint32_t backspaces;
    int32_t consumed;   /* nonzero: do not deliver the original key; text carries it */
    char *text; /* NUL-terminated UTF-8, or NULL if nothing to type */
} RtCorrection;

/* New engine: Auto mode, live typing on, US layout. NULL on failure. */
RtEngine *rt_engine_new(void);
/* Frees and sets *engine to NULL; calling again is harmless. */
void rt_engine_free(RtEngine **engine);
/* Zeroes and frees c->text, sets it to NULL; safe to repeat. */
void rt_correction_free(RtCorrection *c);

/* Auto corrects; Suggest/Manual pass keys through untouched. */
int rt_set_mode(RtEngine *engine, int mode);
/* Show Thai while a word is typed (nonzero = on); off judges words at their end. */
int rt_set_live_typing(RtEngine *engine, int on);
/* Report the active input source. */
int rt_set_layout(RtEngine *engine, int layout);

/* A printable key, named by what it types on US QWERTY (one UTF-8 char,
 * `len` bytes). shift upper-cases a lower-case letter; caps = CapsLock state.
 * `out` is cleared first and filled on RT_OK. */
int rt_key(RtEngine *engine, const char *utf8, size_t len, int shift, int caps,
           RtCorrection *out);
/* Space / Enter / Tab, given as the character it types. */
int rt_boundary(RtEngine *engine, const char *utf8, size_t len, RtCorrection *out);
int rt_backspace(RtEngine *engine, RtCorrection *out);

#ifdef __cplusplus
}
#endif
#endif
