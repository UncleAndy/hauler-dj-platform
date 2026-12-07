// Airwindows PhaseNudge (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_PhaseNudge
#include "PhaseNudge.h"
#include "PhaseNudge.cpp"
#include "PhaseNudgeProc.cpp"

extern "C" {
void *aw_phasenudge_new(double sample_rate) {
    auto *effect = new PhaseNudge(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    // A host calls resume() after the rate: the effect builds its coefficients there.
    effect->resume();
    return effect;
}

void aw_phasenudge_free(void *self) { delete static_cast<PhaseNudge *>(self); }

// The effect's own count: asking an Airwindows effect for a parameter it does not have reaches a bare
// `throw;` in its setParameter, and a bare throw terminates the process.
int aw_phasenudge_parameters() { return kNumParameters; }

void aw_phasenudge_param(void *self, int index, float value) {
    static_cast<PhaseNudge *>(self)->setParameter(index, value);
}

void aw_phasenudge_process(void *self, const float *in_left, const float *in_right, float *out_left,
                     float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<PhaseNudge *>(self)->processReplacing(inputs, outputs, frames);
}
}
