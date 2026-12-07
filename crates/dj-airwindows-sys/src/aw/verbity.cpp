// Airwindows Verbity (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_Verbity
#include "Verbity.h"
#include "Verbity.cpp"
#include "VerbityProc.cpp"

extern "C" {
void *aw_verbity_new(double sample_rate) {
    auto *effect = new Verbity(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    // A host calls resume() after the rate: the effect builds its coefficients there, and without it some of them
    // divide by a rate that was never taken up.
    effect->resume();
    return effect;
}

void aw_verbity_free(void *self) { delete static_cast<Verbity *>(self); }

int aw_verbity_parameters() { return 4; }

void aw_verbity_param(void *self, int index, float value) {
    static_cast<Verbity *>(self)->setParameter(index, value);
}

void aw_verbity_process(void *self, const float *in_left, const float *in_right, float *out_left,
                              float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<Verbity *>(self)->processReplacing(inputs, outputs, frames);
}
}
