// A stand-in for the VST2 headers an Airwindows effect was written against: only what the DSP and the constructor
// touch. Nothing here is a host; the effect is driven by our own C calls (see aw_*.cpp wrappers).
#pragma once
#include <cstdint>
#include <cmath>

typedef int32_t VstInt32;
typedef intptr_t VstIntPtr;
typedef intptr_t audioMasterCallback;
typedef float VstFloat32;
typedef int VstPlugCategory;

enum { kPlugCategEffect = 1, kPlugCategUnknown = 0 };
enum { kVstMaxProgNameLen = 24, kVstMaxParamStrLen = 8, kVstMaxEffectNameLen = 32,
       kVstMaxVendorStrLen = 64, kVstMaxProductStrLen = 64 };

class AudioEffect {
public:
    virtual ~AudioEffect() {}
};

class AudioEffectX : public AudioEffect {
public:
    AudioEffectX(audioMasterCallback, VstInt32, VstInt32) : sampleRate(44100.0f), blockSize(512) {}
    virtual ~AudioEffectX() {}

    float getSampleRate() const { return sampleRate; }
    void setSampleRate(float rate) { if (rate > 0.0f) sampleRate = rate; }
    VstInt32 getBlockSize() const { return blockSize; }
    void setBlockSize(VstInt32 size) { if (size > 0) blockSize = size; }

    void setNumInputs(VstInt32) {}
    void setNumOutputs(VstInt32) {}
    void setUniqueID(VstInt32) {}
    void setInitialDelay(VstInt32) {}
    void canProcessReplacing(bool = true) {}
    void canDoubleReplacing(bool = true) {}
    void programsAreChunks(bool = true) {}
    void setNumPrograms(VstInt32) {}
    void setNumParameters(VstInt32) {}
    virtual void suspend() {}
    virtual void resume() {}

private:
    float sampleRate;
    VstInt32 blockSize;
};

// The VST2 string helpers the Airwindows code calls when it names a parameter: nothing here is audio.
#include <cstdio>
#include <cstring>

inline void vst_strncpy(char *destination, const char *source, size_t maxLength) {
    if (maxLength == 0) return;
    std::strncpy(destination, source, maxLength);
    destination[maxLength - 1] = '\0';
}

inline void float2string(float value, char *text, VstInt32 maxLength) {
    std::snprintf(text, static_cast<size_t>(maxLength), "%f", value);
}

inline void int2string(VstInt32 value, char *text, VstInt32 maxLength) {
    std::snprintf(text, static_cast<size_t>(maxLength), "%d", value);
}

inline void dB2string(float value, char *text, VstInt32 maxLength) {
    std::snprintf(text, static_cast<size_t>(maxLength), "%.2f dB", value);
}

inline void Hz2string(float value, char *text, VstInt32 maxLength) {
    std::snprintf(text, static_cast<size_t>(maxLength), "%.2f Hz", value);
}

inline void ms2string(float value, char *text, VstInt32 maxLength) {
    std::snprintf(text, static_cast<size_t>(maxLength), "%.2f ms", value);
}
