// Airwindows Galactic (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_Galactic
#include "Galactic.h"
#include "Galactic.cpp"
#include "GalacticProc.cpp"

extern "C" {
void *aw_galactic_new(double sample_rate) {
    auto *effect = new Galactic(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    // A host calls resume() after the rate: the effect builds its coefficients there.
    effect->resume();
    return effect;
}

void aw_galactic_free(void *self) { delete static_cast<Galactic *>(self); }

int aw_galactic_parameters() { return 5; }

void aw_galactic_param(void *self, int index, float value) {
    static_cast<Galactic *>(self)->setParameter(index, value);
}

void aw_galactic_process(void *self, const float *in_left, const float *in_right, float *out_left,
                     float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<Galactic *>(self)->processReplacing(inputs, outputs, frames);
}
}
