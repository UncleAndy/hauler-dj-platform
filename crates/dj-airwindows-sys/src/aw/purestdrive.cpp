// Airwindows PurestDrive (MIT, Copyright (c) Chris Johnson) behind a C ABI: one instance, its parameters by number,
// and a block of stereo audio. The shim next to this file stands in for the VST2 headers the effect was
// written against; nothing here is a plugin host.

#define createEffectInstance createEffectInstance_PurestDrive
#include "PurestDrive.h"
#include "PurestDrive.cpp"
#include "PurestDriveProc.cpp"

extern "C" {
void *aw_purestdrive_new(double sample_rate) {
    auto *effect = new PurestDrive(0);
    effect->setSampleRate(static_cast<float>(sample_rate));
    effect->resume();
    return effect;
}

void aw_purestdrive_free(void *self) { delete static_cast<PurestDrive *>(self); }

// The effect's own count: a parameter it does not have reaches a bare `throw;` in its setParameter.
int aw_purestdrive_parameters() { return kNumParameters; }

void aw_purestdrive_param(void *self, int index, float value) {
    static_cast<PurestDrive *>(self)->setParameter(index, value);
}

void aw_purestdrive_process(void *self, const float *in_left, const float *in_right, float *out_left,
                     float *out_right, int frames) {
    float *inputs[2] = { const_cast<float *>(in_left), const_cast<float *>(in_right) };
    float *outputs[2] = { out_left, out_right };
    static_cast<PurestDrive *>(self)->processReplacing(inputs, outputs, frames);
}
}
