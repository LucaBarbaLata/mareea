/* Opens a PulseAudio playback stream through libpulse-simple (loaded at run time), writes one
   second of silence and reports what libpulse says, to compare sample formats and libpulse
   builds against webOS's PulseAudio 9. Usage: patest <format: s16le|float32le> [rate] */
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>

typedef struct { int format; uint32_t rate; uint8_t channels; } sample_spec;
typedef void *(*simple_new_fn)(const char *, const char *, int, const char *, const char *, const sample_spec *, const void *, const void *, int *);
typedef int (*simple_write_fn)(void *, const void *, size_t, int *);
typedef int (*simple_drain_fn)(void *, int *);
typedef void (*simple_free_fn)(void *);
typedef const char *(*strerror_fn)(int);

int main(int argc, char **argv) {
    const char *fmt = argc > 1 ? argv[1] : "float32le";
    uint32_t rate = argc > 2 ? (uint32_t)atoi(argv[2]) : 44100;
    void *lib = dlopen("libpulse-simple.so.0", RTLD_NOW);
    void *core = dlopen("libpulse.so.0", RTLD_NOW);
    if (!lib || !core) { printf("dlopen: %s\n", dlerror()); return 2; }
    simple_new_fn snew = (simple_new_fn)dlsym(lib, "pa_simple_new");
    simple_write_fn swrite = (simple_write_fn)dlsym(lib, "pa_simple_write");
    simple_drain_fn sdrain = (simple_drain_fn)dlsym(lib, "pa_simple_drain");
    simple_free_fn sfree = (simple_free_fn)dlsym(lib, "pa_simple_free");
    strerror_fn serr = (strerror_fn)dlsym(core, "pa_strerror");
    const char *(*version)(void) = (const char *(*)(void))dlsym(core, "pa_get_library_version");
    /* PA_SAMPLE_S16LE = 3, PA_SAMPLE_FLOAT32LE = 5; PA_STREAM_PLAYBACK = 1 */
    sample_spec ss = { strcmp(fmt, "s16le") == 0 ? 3 : 5, rate, 2 };
    int error = 0;
    printf("libpulse %s, %s %u Hz\n", version ? version() : "?", fmt, rate);
    void *s = snew(NULL, "patest", 1, NULL, "music", &ss, NULL, NULL, &error);
    if (!s) { printf("pa_simple_new failed: %s (%d)\n", serr(error), error); return 1; }
    size_t bytes = (size_t)rate * 2 * (ss.format == 3 ? 2 : 4);
    void *silence = calloc(1, bytes);
    if (swrite(s, silence, bytes, &error) < 0) { printf("pa_simple_write failed: %s (%d)\n", serr(error), error); return 1; }
    if (sdrain(s, &error) < 0) { printf("pa_simple_drain failed: %s (%d)\n", serr(error), error); return 1; }
    sfree(s);
    printf("ok: wrote and drained one second\n");
    return 0;
}
