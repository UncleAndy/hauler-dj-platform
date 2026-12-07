// Airwindows TapeDelay2 (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_TapeDelay2
#include "TapeDelay2.h"
#include "TapeDelay2.cpp"
#include "TapeDelay2Proc.cpp"

extern "C" {
void *aw_tapedelay2_new(double sample_rate) {
    auto *effect = new TapeDelay2(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    // A host calls resume() after the rate: the effect builds its coefficients there.
    effect->resume();
    return effect;
}

void aw_tapedelay2_free(void *self) { delete static_cast<TapeDelay2 *>(self); }

// The effect's own count: asking an Airwindows effect for a parameter it does not have reaches a bare
// `throw;` in its setParameter, and a bare throw terminates the process.
int aw_tapedelay2_parameters() { return kNumParameters; }

void aw_tapedelay2_param(void *self, int index, float value) {
    static_cast<TapeDelay2 *>(self)->setParameter(index, value);
}

void aw_tapedelay2_process(void *self, const float *in_left, const float *in_right, float *out_left,
                     float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<TapeDelay2 *>(self)->processReplacing(inputs, outputs, frames);
}
}
