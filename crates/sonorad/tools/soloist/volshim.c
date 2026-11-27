/* libpulse.so.0 for Soloist alone, on the TV.
 *
 * Soloist sets its own volume as the volume of its PulseAudio stream and reads it back. On the TV
 * the volume a listener moves is the TV's own (sonorad follows Soloist's volume from Spotify Connect
 * and sets the TV to it), so the stream must always play at full level: an attenuation here would be
 * digital, at 16 bit, before the TV's. This library stands in front of the real libpulse (renamed
 * libpulse-real.so.0 and loaded as a dependency of this one, so every other call goes straight to
 * it) and changes three calls: a volume Soloist sets is remembered and the stream gets 100% instead,
 * or silence for exactly 0 (the soloist crate mutes it so while it skips to a track); a stream it
 * opens with a volume opens at 100%; and the stream's details Soloist asks for carry the volume it
 * set, so it never sees a change it did not make.
 *
 * Build: tools/soloist/build-shim.sh. Soloist finds it first through run.sh's --library-path. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <pulse/pulseaudio.h>

static void *real(const char *name) {
    static void *lib;
    if (!lib)
        lib = dlopen("libpulse-real.so.0", RTLD_NOW | RTLD_NOLOAD);
    if (!lib)
        lib = dlopen("libpulse-real.so.0", RTLD_NOW);
    return lib ? dlsym(lib, name) : NULL;
}

/* What Soloist last set, to hand back when it asks. */
static pa_cvolume wanted;
static int known;

/* Full level, or silence when silence was asked for. */
static const pa_cvolume *applied(const pa_cvolume *asked, pa_cvolume *out) {
    wanted = *asked;
    known = 1;
    pa_volume_t top = pa_cvolume_max(asked);
    /* on Soloist's stderr, which sonorad logs at debug: how Soloist's percent maps to PulseAudio */
    fprintf(stderr, "volshim: Soloist asked %u of %u, playing %s\n", top, PA_VOLUME_NORM,
            top == PA_VOLUME_MUTED ? "muted" : "at full level");
    return pa_cvolume_set(out, asked->channels, top == PA_VOLUME_MUTED ? PA_VOLUME_MUTED : PA_VOLUME_NORM);
}

pa_operation *pa_context_set_sink_input_volume(pa_context *c, uint32_t idx, const pa_cvolume *volume,
                                               pa_context_success_cb_t cb, void *userdata) {
    typedef pa_operation *(*fn)(pa_context *, uint32_t, const pa_cvolume *, pa_context_success_cb_t, void *);
    static fn next;
    if (!next)
        next = (fn)real("pa_context_set_sink_input_volume");
    pa_cvolume out;
    return next(c, idx, volume ? applied(volume, &out) : volume, cb, userdata);
}

int pa_stream_connect_playback(pa_stream *s, const char *dev, const pa_buffer_attr *attr, pa_stream_flags_t flags,
                               const pa_cvolume *volume, pa_stream *sync_stream) {
    typedef int (*fn)(pa_stream *, const char *, const pa_buffer_attr *, pa_stream_flags_t, const pa_cvolume *,
                      pa_stream *);
    static fn next;
    if (!next)
        next = (fn)real("pa_stream_connect_playback");
    pa_cvolume out;
    return next(s, dev, attr, flags, volume ? applied(volume, &out) : volume, sync_stream);
}

struct relay {
    pa_sink_input_info_cb_t cb;
    void *userdata;
};

static void relay_info(pa_context *c, const pa_sink_input_info *i, int eol, void *userdata) {
    struct relay *r = userdata;
    if (i && known && wanted.channels == i->volume.channels) {
        pa_sink_input_info told = *i;
        told.volume = wanted;
        r->cb(c, &told, eol, r->userdata);
    } else {
        r->cb(c, i, eol, r->userdata);
    }
    if (eol)
        free(r);
}

pa_operation *pa_context_get_sink_input_info(pa_context *c, uint32_t idx, pa_sink_input_info_cb_t cb,
                                             void *userdata) {
    typedef pa_operation *(*fn)(pa_context *, uint32_t, pa_sink_input_info_cb_t, void *);
    static fn next;
    if (!next)
        next = (fn)real("pa_context_get_sink_input_info");
    if (!cb)
        return next(c, idx, cb, userdata);
    struct relay *r = malloc(sizeof *r);
    if (!r)
        return next(c, idx, cb, userdata);
    r->cb = cb;
    r->userdata = userdata;
    pa_operation *o = next(c, idx, relay_info, r);
    if (!o)
        free(r);
    return o;
}
