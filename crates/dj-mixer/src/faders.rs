//! Where a channel fader really is, and whether the hand owns it.
//!
//! A controller's fader reports its own position, and the strip holds another one: the value the mix uses. When
//! the two differ by a lot — the DJ left the fader at 30 % and the app has it at unity — the first movement of
//! the hand must not throw the sound to wherever the hand happens to be standing. So the hand **takes** the
//! fader only when it comes close to the software value, and until then its position is only remembered, for the
//! mark the window draws under the slider (owner's decision, 03.12).
//!
//! Two radii, and the difference is the owner's own wording: one percent — «в пределах одного шага» for a
//! seven-bit fader — when the hand arrives from elsewhere, and five percent right after the hand was already
//! driving, so a quick move does not lose the grip it had a moment ago.

/// How close the hand has to come before it takes the fader, in fader units.
pub const PICKUP_RADIUS: f32 = 0.01;
/// The same, while the fader was under the hand a moment ago.
pub const PICKUP_RADIUS_RECENT: f32 = 0.05;
/// How long «a moment ago» lasts.
pub const RECENT_SECONDS: u32 = 2;

/// The hand's side of every channel fader.
#[derive(Debug, Clone)]
pub struct FaderBank {
    /// The value the mix uses.
    software: Vec<f32>,
    /// Where the hand stands, as the controller last said.
    hardware: Vec<f32>,
    /// True while the hand drives the software value.
    attached: Vec<bool>,
    /// When the hand last drove it, in device samples.
    last_attached: Vec<Option<u64>>,
    /// Device rate, for turning the window's seconds into samples.
    rate: u32,
}

impl FaderBank {
    #[must_use]
    pub fn new(channels: usize, rate: u32) -> Self {
        Self {
            software: vec![0.0; channels],
            hardware: vec![0.0; channels],
            // A strip starts as the hand's: nothing has moved it behind the DJ's back yet.
            attached: vec![true; channels],
            last_attached: vec![None; channels],
            rate,
        }
    }

    /// Tell the bank the rate the device runs at, once the driver knows it.
    pub fn set_rate(&mut self, rate: u32) {
        self.rate = rate;
    }

    fn slot(&mut self, index: usize) {
        if self.software.len() <= index {
            let missing = index + 1 - self.software.len();
            self.software.extend(std::iter::repeat_n(0.0, missing));
            self.hardware.extend(std::iter::repeat_n(0.0, missing));
            self.attached.extend(std::iter::repeat_n(true, missing));
            self.last_attached
                .extend(std::iter::repeat_n(None, missing));
        }
    }

    /// The value the mix uses.
    #[must_use]
    pub fn software(&self, index: usize) -> f32 {
        self.software.get(index).copied().unwrap_or(0.0)
    }

    /// Where the hand stands, when it has said anything at all.
    #[must_use]
    pub fn hardware(&self, index: usize) -> f32 {
        self.hardware.get(index).copied().unwrap_or(0.0)
    }

    /// True while the hand drives the fader.
    #[must_use]
    pub fn attached(&self, index: usize) -> bool {
        self.attached.get(index).copied().unwrap_or(true)
    }

    /// The software value was written by the mix itself, not by the hand: the hand lets go.
    ///
    /// The moment of the last grab is kept, so a hand that goes for the fader again right after a fade still
    /// has the wider radius.
    pub fn set_software(&mut self, index: usize, position: f32) {
        if !position.is_finite() {
            return;
        }
        self.slot(index);
        self.software[index] = position.clamp(0.0, 1.0);
        self.attached[index] = false;
    }

    /// The software value moved without taking anything from the hand — a strip's own setting, not a gesture.
    pub fn adopt(&mut self, index: usize, position: f32) {
        if !position.is_finite() {
            return;
        }
        self.slot(index);
        self.software[index] = position.clamp(0.0, 1.0);
    }

    /// The hand moved. True when the software fader followed it.
    pub fn hardware_moved(&mut self, index: usize, position: f32, clock: u64) -> bool {
        if !position.is_finite() {
            return false;
        }
        self.slot(index);
        let position = position.clamp(0.0, 1.0);
        self.hardware[index] = position;
        if !self.attached[index] {
            let window = u64::from(self.rate).saturating_mul(u64::from(RECENT_SECONDS));
            let recent =
                self.last_attached[index].is_some_and(|when| clock.saturating_sub(when) <= window);
            let radius = if recent {
                PICKUP_RADIUS_RECENT
            } else {
                PICKUP_RADIUS
            };
            if (position - self.software[index]).abs() <= radius {
                self.attached[index] = true;
            }
        }
        if self.attached[index] {
            self.software[index] = position;
            self.last_attached[index] = Some(clock);
            return true;
        }
        false
    }
}
