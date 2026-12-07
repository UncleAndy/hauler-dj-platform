// Airwindows PurestEcho (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_PurestEcho
#include "PurestEcho.h"
#include "PurestEcho.cpp"
#include "PurestEchoProc.cpp"

extern "C" {
void *aw_purestecho_new(double sample_rate) {
    auto *effect = new PurestEcho(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    // A host calls resume() after the rate: the effect builds its coefficients there.
    effect->resume();
    return effect;
}

void aw_purestecho_free(void *self) { delete static_cast<PurestEcho *>(self); }

// The effect's own count: asking an Airwindows effect for a parameter it does not have reaches a bare
// `throw;` in its setParameter, and a bare throw terminates the process.
int aw_purestecho_parameters() { return kNumParameters; }

void aw_purestecho_param(void *self, int index, float value) {
    static_cast<PurestEcho *>(self)->setParameter(index, value);
}

void aw_purestecho_process(void *self, const float *in_left, const float *in_right, float *out_left,
                     float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<PurestEcho *>(self)->processReplacing(inputs, outputs, frames);
}
}
