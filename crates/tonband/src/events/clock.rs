#[derive(Debug)]
pub struct MidiClockSync {
    last_tick_us: u64,
    ema_delta_us: f32,
    count: usize,
}

impl MidiClockSync {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            last_tick_us: 0,
            ema_delta_us: 0.0,
            count: 0,
        }
    }
}

impl Default for MidiClockSync {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiClockSync {
    pub fn process_tick(&mut self, now_us: u64) -> Option<f32> {
        if self.last_tick_us != 0 {
            let delta = now_us.saturating_sub(self.last_tick_us) as u32;

            if delta < 200_000 {
                let delta_f32 = delta as f32;
                if self.count == 0 {
                    self.ema_delta_us = delta_f32;
                } else {
                    let alpha = if self.count < 12 { 0.3 } else { 0.1 };
                    self.ema_delta_us = (alpha * delta_f32) + ((1.0 - alpha) * self.ema_delta_us);
                }

                self.count += 1;
            } else {
                self.count = 0;
            }
        }
        self.last_tick_us = now_us;

        if self.count >= 2 {
            let us_per_beat = self.ema_delta_us * 24.0;
            if us_per_beat > 0.0 {
                let bpm = 60_000_000.0 / us_per_beat;
                return Some(bpm.clamp(20.0, 300.0));
            }
        }
        None
    }

    pub const fn reset_sync(&mut self) {
        self.last_tick_us = 0;
        self.count = 0;
    }
}
