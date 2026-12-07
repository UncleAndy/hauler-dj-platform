// Airwindows Highpass (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_Highpass
#include "Highpass.h"
#include "Highpass.cpp"
#include "HighpassProc.cpp"

extern "C" {
void *aw_highpass_new(double sample_rate) {
    auto *effect = new Highpass(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    effect->resume();
    return effect;
}

void aw_highpass_free(void *self) { delete static_cast<Highpass *>(self); }

// The effect's own count: a parameter it does not have reaches a bare `throw;` in its setParameter.
int aw_highpass_parameters() { return kNumParameters; }

void aw_highpass_param(void *self, int index, float value) {
    static_cast<Highpass *>(self)->setParameter(index, value);
}

void aw_highpass_process(void *self, const float *in_left, const float *in_right, float *out_left,
                     float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<Highpass *>(self)->processReplacing(inputs, outputs, frames);
}
}
