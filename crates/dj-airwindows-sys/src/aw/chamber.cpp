// Airwindows Chamber (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_Chamber
#include "Chamber.h"
#include "Chamber.cpp"
#include "ChamberProc.cpp"

extern "C" {
void *aw_chamber_new(double sample_rate) {
    auto *effect = new Chamber(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    // A host calls resume() after the rate: the effect builds its coefficients there.
    effect->resume();
    return effect;
}

void aw_chamber_free(void *self) { delete static_cast<Chamber *>(self); }

// The effect's own count, not a number written here: asking an Airwindows effect for a parameter it does not
// have reaches a bare `throw;` in its setParameter, and a bare throw terminates the process (measured with
// AtmosphereBuss, whose one parameter was reported as five).
int aw_chamber_parameters() { return kNumParameters; }

void aw_chamber_param(void *self, int index, float value) {
    static_cast<Chamber *>(self)->setParameter(index, value);
}

void aw_chamber_process(void *self, const float *in_left, const float *in_right, float *out_left,
                     float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<Chamber *>(self)->processReplacing(inputs, outputs, frames);
}
}
