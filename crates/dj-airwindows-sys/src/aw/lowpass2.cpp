// Airwindows Lowpass2 (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_Lowpass2
#include "Lowpass2.h"
#include "Lowpass2.cpp"
#include "Lowpass2Proc.cpp"

extern "C" {
void *aw_lowpass2_new(double sample_rate) {
    auto *effect = new Lowpass2(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    effect->resume();
    return effect;
}

void aw_lowpass2_free(void *self) { delete static_cast<Lowpass2 *>(self); }

// The effect's own count: a parameter it does not have reaches a bare `throw;` in its setParameter.
int aw_lowpass2_parameters() { return kNumParameters; }

void aw_lowpass2_param(void *self, int index, float value) {
    static_cast<Lowpass2 *>(self)->setParameter(index, value);
}

void aw_lowpass2_process(void *self, const float *in_left, const float *in_right, float *out_left,
                     float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<Lowpass2 *>(self)->processReplacing(inputs, outputs, frames);
}
}
