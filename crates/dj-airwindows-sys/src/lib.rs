//! Airwindows effects behind a C ABI, and nothing else: Signalsmith Stretch already lives in `dj-stretch-sys`.
//!
//! The effects are MIT and compiled here by `cc` from `vendor/airwindows` (a git submodule), hidden behind C so that the
//! rest of the platform never sees C++: an effect here is a handle, a few numbers and a stereo block.
//!
//! The Airwindows sources are VST2 plugins. They are not hosted as plugins — `src/aw/audioeffectx.h` stands in for the
//! two headers their DSP was written against, and each effect gets a small wrapper that constructs it, sets a parameter
//! by number and pushes a block of audio through `processReplacing`.

/// Every Airwindows effect takes its parameters as plain floats between zero and one, and so does this wrapper.
mod airwindows {
    use std::ffi::c_void;

    unsafe extern "C" {
        pub fn aw_verbity_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_verbity_free(self_: *mut c_void);
        pub fn aw_verbity_parameters() -> i32;
        pub fn aw_verbity_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_verbity_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_galactic_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_galactic_free(self_: *mut c_void);
        pub fn aw_galactic_parameters() -> i32;
        pub fn aw_galactic_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_galactic_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_chamber_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_chamber_free(self_: *mut c_void);
        pub fn aw_chamber_parameters() -> i32;
        pub fn aw_chamber_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_chamber_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_purestecho_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_purestecho_free(self_: *mut c_void);
        pub fn aw_purestecho_parameters() -> i32;
        pub fn aw_purestecho_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_purestecho_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_echojam_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_echojam_free(self_: *mut c_void);
        pub fn aw_echojam_parameters() -> i32;
        pub fn aw_echojam_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_echojam_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_tapedelay2_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_tapedelay2_free(self_: *mut c_void);
        pub fn aw_tapedelay2_parameters() -> i32;
        pub fn aw_tapedelay2_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_tapedelay2_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_chorus_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_chorus_free(self_: *mut c_void);
        pub fn aw_chorus_parameters() -> i32;
        pub fn aw_chorus_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_chorus_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_tremolo_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_tremolo_free(self_: *mut c_void);
        pub fn aw_tremolo_parameters() -> i32;
        pub fn aw_tremolo_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_tremolo_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_vibrato_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_vibrato_free(self_: *mut c_void);
        pub fn aw_vibrato_parameters() -> i32;
        pub fn aw_vibrato_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_vibrato_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_autopan_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_autopan_free(self_: *mut c_void);
        pub fn aw_autopan_parameters() -> i32;
        pub fn aw_autopan_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_autopan_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_ringmodulator_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_ringmodulator_free(self_: *mut c_void);
        pub fn aw_ringmodulator_parameters() -> i32;
        pub fn aw_ringmodulator_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_ringmodulator_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_phasenudge_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_phasenudge_free(self_: *mut c_void);
        pub fn aw_phasenudge_parameters() -> i32;
        pub fn aw_phasenudge_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_phasenudge_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_lowpass_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_lowpass_free(self_: *mut c_void);
        pub fn aw_lowpass_parameters() -> i32;
        pub fn aw_lowpass_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_lowpass_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_highpass_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_highpass_free(self_: *mut c_void);
        pub fn aw_highpass_parameters() -> i32;
        pub fn aw_highpass_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_highpass_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_biquadplus_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_biquadplus_free(self_: *mut c_void);
        pub fn aw_biquadplus_parameters() -> i32;
        pub fn aw_biquadplus_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_biquadplus_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_lowpass2_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_lowpass2_free(self_: *mut c_void);
        pub fn aw_lowpass2_parameters() -> i32;
        pub fn aw_lowpass2_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_lowpass2_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_highpass2_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_highpass2_free(self_: *mut c_void);
        pub fn aw_highpass2_parameters() -> i32;
        pub fn aw_highpass2_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_highpass2_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_purestdrive_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_purestdrive_free(self_: *mut c_void);
        pub fn aw_purestdrive_parameters() -> i32;
        pub fn aw_purestdrive_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_purestdrive_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_gatelope_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_gatelope_free(self_: *mut c_void);
        pub fn aw_gatelope_parameters() -> i32;
        pub fn aw_gatelope_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_gatelope_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_buttercomp2_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_buttercomp2_free(self_: *mut c_void);
        pub fn aw_buttercomp2_parameters() -> i32;
        pub fn aw_buttercomp2_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_buttercomp2_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_adclip8_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_adclip8_free(self_: *mut c_void);
        pub fn aw_adclip8_parameters() -> i32;
        pub fn aw_adclip8_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_adclip8_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_bitglitter_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_bitglitter_free(self_: *mut c_void);
        pub fn aw_bitglitter_parameters() -> i32;
        pub fn aw_bitglitter_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_bitglitter_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_drive_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_drive_free(self_: *mut c_void);
        pub fn aw_drive_parameters() -> i32;
        pub fn aw_drive_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_drive_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

        pub fn aw_pressure6_new(sample_rate: f64) -> *mut c_void;
        pub fn aw_pressure6_free(self_: *mut c_void);
        pub fn aw_pressure6_parameters() -> i32;
        pub fn aw_pressure6_param(self_: *mut c_void, index: i32, value: f32);
        pub fn aw_pressure6_process(
            self_: *mut c_void,
            in_left: *const f32,
            in_right: *const f32,
            out_left: *mut f32,
            out_right: *mut f32,
            frames: i32,
        );

    }

    /// One Airwindows effect, whatever its name: the four calls every one of them has.
    pub struct Effect {
        handle: *mut c_void,
        /// Kept with the handle so that a rebuilt effect is made the same way it was first made; reading it is not
        /// needed once the handle exists, which is why the field is allowed to look unused.
        #[allow(dead_code)]
        new_fn: unsafe extern "C" fn(f64) -> *mut c_void,
        free_fn: unsafe extern "C" fn(*mut c_void),
        param_fn: unsafe extern "C" fn(*mut c_void, i32, f32),
        process_fn:
            unsafe extern "C" fn(*mut c_void, *const f32, *const f32, *mut f32, *mut f32, i32),
        parameters: i32,
    }

    // The handle is owned by this struct and never shared; the effect is not thread safe, and neither is this.
    unsafe impl Send for Effect {}

    impl Effect {
        fn make(
            sample_rate: f64,
            new_fn: unsafe extern "C" fn(f64) -> *mut c_void,
            free_fn: unsafe extern "C" fn(*mut c_void),
            parameters_fn: unsafe extern "C" fn() -> i32,
            param_fn: unsafe extern "C" fn(*mut c_void, i32, f32),
            process_fn: unsafe extern "C" fn(
                *mut c_void,
                *const f32,
                *const f32,
                *mut f32,
                *mut f32,
                i32,
            ),
        ) -> Self {
            let handle = unsafe { new_fn(sample_rate) };
            let parameters = unsafe { parameters_fn() };
            Self {
                handle,
                new_fn,
                free_fn,
                param_fn,
                process_fn,
                parameters,
            }
        }

        /// Verbity: an Airwindows room.
        pub fn verbity(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_verbity_new,
                aw_verbity_free,
                aw_verbity_parameters,
                aw_verbity_param,
                aw_verbity_process,
            )
        }

        /// Galactic: an Airwindows plate.
        pub fn galactic(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_galactic_new,
                aw_galactic_free,
                aw_galactic_parameters,
                aw_galactic_param,
                aw_galactic_process,
            )
        }

        /// Chamber: an Airwindows hall.
        pub fn chamber(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_chamber_new,
                aw_chamber_free,
                aw_chamber_parameters,
                aw_chamber_param,
                aw_chamber_process,
            )
        }

        /// PurestEcho: four taps at quarters of a time.
        pub fn purestecho(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_purestecho_new,
                aw_purestecho_free,
                aw_purestecho_parameters,
                aw_purestecho_param,
                aw_purestecho_process,
            )
        }

        /// Echojam: a single echo with a jam control.
        pub fn echojam(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_echojam_new,
                aw_echojam_free,
                aw_echojam_parameters,
                aw_echojam_param,
                aw_echojam_process,
            )
        }

        /// TapeDelay2: a tape echo.
        pub fn tapedelay2(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_tapedelay2_new,
                aw_tapedelay2_free,
                aw_tapedelay2_parameters,
                aw_tapedelay2_param,
                aw_tapedelay2_process,
            )
        }

        /// Chorus (Airwindows, MIT).
        pub fn chorus(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_chorus_new,
                aw_chorus_free,
                aw_chorus_parameters,
                aw_chorus_param,
                aw_chorus_process,
            )
        }

        /// Tremolo (Airwindows, MIT).
        pub fn tremolo(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_tremolo_new,
                aw_tremolo_free,
                aw_tremolo_parameters,
                aw_tremolo_param,
                aw_tremolo_process,
            )
        }

        /// Vibrato (Airwindows, MIT).
        pub fn vibrato(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_vibrato_new,
                aw_vibrato_free,
                aw_vibrato_parameters,
                aw_vibrato_param,
                aw_vibrato_process,
            )
        }

        /// AutoPan (Airwindows, MIT).
        pub fn autopan(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_autopan_new,
                aw_autopan_free,
                aw_autopan_parameters,
                aw_autopan_param,
                aw_autopan_process,
            )
        }

        /// RingModulator (Airwindows, MIT).
        pub fn ringmodulator(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_ringmodulator_new,
                aw_ringmodulator_free,
                aw_ringmodulator_parameters,
                aw_ringmodulator_param,
                aw_ringmodulator_process,
            )
        }

        /// PhaseNudge (Airwindows, MIT).
        pub fn phasenudge(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_phasenudge_new,
                aw_phasenudge_free,
                aw_phasenudge_parameters,
                aw_phasenudge_param,
                aw_phasenudge_process,
            )
        }

        /// Lowpass (Airwindows, MIT).
        pub fn lowpass(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_lowpass_new,
                aw_lowpass_free,
                aw_lowpass_parameters,
                aw_lowpass_param,
                aw_lowpass_process,
            )
        }

        /// Highpass (Airwindows, MIT).
        pub fn highpass(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_highpass_new,
                aw_highpass_free,
                aw_highpass_parameters,
                aw_highpass_param,
                aw_highpass_process,
            )
        }

        /// BiquadPlus (Airwindows, MIT).
        pub fn biquadplus(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_biquadplus_new,
                aw_biquadplus_free,
                aw_biquadplus_parameters,
                aw_biquadplus_param,
                aw_biquadplus_process,
            )
        }

        /// Lowpass2 (Airwindows, MIT).
        pub fn lowpass2(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_lowpass2_new,
                aw_lowpass2_free,
                aw_lowpass2_parameters,
                aw_lowpass2_param,
                aw_lowpass2_process,
            )
        }

        /// Highpass2 (Airwindows, MIT).
        pub fn highpass2(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_highpass2_new,
                aw_highpass2_free,
                aw_highpass2_parameters,
                aw_highpass2_param,
                aw_highpass2_process,
            )
        }

        /// PurestDrive (Airwindows, MIT).
        pub fn purestdrive(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_purestdrive_new,
                aw_purestdrive_free,
                aw_purestdrive_parameters,
                aw_purestdrive_param,
                aw_purestdrive_process,
            )
        }

        /// Gatelope (Airwindows, MIT).
        pub fn gatelope(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_gatelope_new,
                aw_gatelope_free,
                aw_gatelope_parameters,
                aw_gatelope_param,
                aw_gatelope_process,
            )
        }

        /// ButterComp2 (Airwindows, MIT).
        pub fn buttercomp2(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_buttercomp2_new,
                aw_buttercomp2_free,
                aw_buttercomp2_parameters,
                aw_buttercomp2_param,
                aw_buttercomp2_process,
            )
        }

        /// ADClip8 (Airwindows, MIT).
        pub fn adclip8(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_adclip8_new,
                aw_adclip8_free,
                aw_adclip8_parameters,
                aw_adclip8_param,
                aw_adclip8_process,
            )
        }

        /// BitGlitter (Airwindows, MIT).
        pub fn bitglitter(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_bitglitter_new,
                aw_bitglitter_free,
                aw_bitglitter_parameters,
                aw_bitglitter_param,
                aw_bitglitter_process,
            )
        }

        /// Drive (Airwindows, MIT).
        pub fn drive(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_drive_new,
                aw_drive_free,
                aw_drive_parameters,
                aw_drive_param,
                aw_drive_process,
            )
        }

        /// Pressure6 (Airwindows, MIT).
        pub fn pressure6(sample_rate: f64) -> Self {
            Self::make(
                sample_rate,
                aw_pressure6_new,
                aw_pressure6_free,
                aw_pressure6_parameters,
                aw_pressure6_param,
                aw_pressure6_process,
            )
        }

        pub fn parameters(&self) -> i32 {
            self.parameters
        }

        /// One parameter, zero to one: what the effect's own knob would say.
        pub fn set_parameter(&mut self, index: i32, value: f32) {
            if index < 0 || index >= self.parameters {
                return;
            }
            let value = if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            };
            unsafe { (self.param_fn)(self.handle, index, value) }
        }

        /// A block of stereo audio, in place: the effect writes over what it was given.
        pub fn process(&mut self, left: &mut [f32], right: &mut [f32], frames: usize) {
            if self.handle.is_null() || frames == 0 {
                return;
            }
            let frames = frames.min(left.len()).min(right.len());
            if frames == 0 {
                return;
            }
            let input_left = left.as_ptr();
            let input_right = right.as_ptr();
            unsafe {
                (self.process_fn)(
                    self.handle,
                    input_left,
                    input_right,
                    left.as_mut_ptr(),
                    right.as_mut_ptr(),
                    frames as i32,
                )
            }
        }
    }

    impl Drop for Effect {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe { (self.free_fn)(self.handle) };
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

pub use airwindows::Effect as AirwindowsEffect;
