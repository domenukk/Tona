use super::{ENERGY_FLOOR, HIGH_SPLIT_HZ, LOW_SPLIT_HZ, MUD_SPLIT_HZ, SpectralBalancerNode};
use crate::{
    dsp::{
        ParameterSmoother, ScopedFlushDenormal,
        crossover::{Lr4Allpass, Lr4Crossover, Lr4ThreeWayCrossover},
    },
    fast_math::{FastMathExt, db_to_linear},
};

impl SpectralBalancerNode {
    /// Computes the band gain (dB) needed to move `band_energy`'s fraction to `target`.
    ///
    /// `boost` selects the direction: `false` clamps to `[-max_db, 0]` (cut a dominant band),
    /// `true` clamps to `[0, max_db]` (lift a deficient band). Returns `0.0` when the band is
    /// already on the desired side of the target.
    fn band_gain_db(
        band_energy: f32,
        rest_energy: f32,
        target: f32,
        boost: bool,
        max_db: f32,
    ) -> f32 {
        if band_energy <= ENERGY_FLOOR || target <= 0.0 || target >= 1.0 {
            return 0.0;
        }
        // g² = t/(1-t) · rest/band  (from  g²·band / (g²·band + rest) = target)
        let g_squared = (target / (1.0 - target)) * (rest_energy / band_energy);
        let gain_db = 3.010_3 * g_squared.max(ENERGY_FLOOR).fast_log2();
        if boost {
            gain_db.clamp(0.0, max_db)
        } else {
            gain_db.clamp(-max_db, 0.0)
        }
    }

    /// Processes an interleaved native-rate buffer in place.
    pub fn process_in_place(
        &mut self,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        let _guard = ScopedFlushDenormal::new();
        if !self.enabled || channels == 0 || frames == 0 || raw.is_empty() {
            return;
        }
        self.set_sample_rate(sample_rate);
        if self.crossovers.len() != channels {
            self.crossovers
                .resize_with(channels, Lr4ThreeWayCrossover::default);
            for xover in &mut self.crossovers {
                xover.set_freqs(LOW_SPLIT_HZ, HIGH_SPLIT_HZ, self.sample_rate);
            }
        }
        if self.mud_splitters.len() != channels {
            self.mud_splitters
                .resize_with(channels, Lr4Crossover::default);
            for splitter in &mut self.mud_splitters {
                splitter.set_freq(MUD_SPLIT_HZ, self.sample_rate);
            }
        }
        if self.low_mud_ap.len() != channels {
            self.low_mud_ap.resize_with(channels, Lr4Allpass::default);
            for ap in &mut self.low_mud_ap {
                ap.set_freq(MUD_SPLIT_HZ, self.sample_rate);
            }
        }
        if self.high_mud_ap.len() != channels {
            self.high_mud_ap.resize_with(channels, Lr4Allpass::default);
            for ap in &mut self.high_mud_ap {
                ap.set_freq(MUD_SPLIT_HZ, self.sample_rate);
            }
        }
        if self.high_meters.len() != channels {
            self.high_meters
                .resize_with(channels, Lr4Crossover::default);
            for meter in &mut self.high_meters {
                meter.set_freq(HIGH_SPLIT_HZ, self.sample_rate);
            }
        }
        if self.scratch.len() != channels {
            self.scratch.resize(channels, [0.0; 4]);
        }

        let max_frames = frames.min(raw.len() / channels);
        let alpha = self.detector_alpha;
        let keep = 1.0 - alpha;

        if channels == 2
            && let (
                [xover0, xover1],
                [mud0, mud1],
                [low_ap0, low_ap1],
                [high_ap0, high_ap1],
                [hm0, hm1],
            ) = (
                self.crossovers.as_mut_slice(),
                self.mud_splitters.as_mut_slice(),
                self.low_mud_ap.as_mut_slice(),
                self.high_mud_ap.as_mut_slice(),
                self.high_meters.as_mut_slice(),
            )
        {
            for pair in raw[..max_frames * 2].as_chunks_mut::<2>().0 {
                let [x0, x1] = *pair;
                let (low_raw0, mid_raw0, high_raw0) = xover0.process(x0);
                let (m0, um0) = mud0.process(mid_raw0);
                let l0 = low_ap0.process(low_raw0);
                let h0 = high_ap0.process(high_raw0);
                let hp0 = hm0.process_hp_only(x0);

                let (low_raw1, mid_raw1, high_raw1) = xover1.process(x1);
                let (m1, um1) = mud1.process(mid_raw1);
                let l1 = low_ap1.process(low_raw1);
                let h1 = high_ap1.process(high_raw1);
                let hp1 = hm1.process_hp_only(x1);

                let fe_low = l0 * l0 + l1 * l1;
                let fe_mud = m0 * m0 + m1 * m1;
                let fe_upper_mid = um0 * um0 + um1 * um1;
                let fe_high = hp0 * hp0 + hp1 * hp1;
                let fe_total = x0 * x0 + x1 * x1;

                self.e_low = alpha * fe_low + keep * self.e_low;
                self.e_mud = alpha * fe_mud + keep * self.e_mud;
                self.e_upper_mid = alpha * fe_upper_mid + keep * self.e_upper_mid;
                self.e_high = alpha * fe_high + keep * self.e_high;
                self.e_total = alpha * fe_total + keep * self.e_total;

                let (g_low, g_mud, g_upper_mid, g_high) = Self::step_band_linear_gains_raw(
                    (
                        self.e_low,
                        self.e_mud,
                        self.e_upper_mid,
                        self.e_high,
                        self.e_total,
                    ),
                    (
                        self.low_max_fraction,
                        self.mud_max_fraction,
                        self.mid_min_fraction,
                        self.high_min_fraction,
                        self.high_max_fraction,
                    ),
                    (
                        self.max_low_cut_db,
                        self.max_mud_cut_db,
                        self.max_mid_boost_db,
                        self.max_high_boost_db,
                        self.max_high_cut_db,
                    ),
                    (
                        &mut self.low_gain_db,
                        &mut self.mud_gain_db,
                        &mut self.upper_mid_gain_db,
                        &mut self.high_gain_db,
                    ),
                );
                *pair = [
                    g_low * l0 + g_mud * m0 + g_upper_mid * um0 + g_high * h0,
                    g_low * l1 + g_mud * m1 + g_upper_mid * um1 + g_high * h1,
                ];
            }
            return;
        }

        for f_idx in 0..max_frames {
            // --- Split for correction (phase-coherent 4-way) and MEASURE with true filters ---
            let (mut fe_low, mut fe_mud, mut fe_upper_mid, mut fe_high, mut fe_total) =
                (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
            for c_idx in 0..channels {
                let idx = f_idx * channels + c_idx;
                let x = raw[idx];
                let (low_raw, mid_raw, high_raw) = self.crossovers[c_idx].process(x);
                let (mud, upper_mid) = self.mud_splitters[c_idx].process(mid_raw);
                let low = self.low_mud_ap[c_idx].process(low_raw);
                let high = self.high_mud_ap[c_idx].process(high_raw);
                let hp = self.high_meters[c_idx].process_hp_only(x);
                self.scratch[c_idx] = [low, mud, upper_mid, high];
                fe_low += low * low;
                fe_mud += mud * mud;
                fe_upper_mid += upper_mid * upper_mid;
                fe_high += hp * hp;
                fe_total += x * x;
            }
            self.e_low = alpha * fe_low + keep * self.e_low;
            self.e_mud = alpha * fe_mud + keep * self.e_mud;
            self.e_upper_mid = alpha * fe_upper_mid + keep * self.e_upper_mid;
            self.e_high = alpha * fe_high + keep * self.e_high;
            self.e_total = alpha * fe_total + keep * self.e_total;

            let (g_low, g_mud, g_upper_mid, g_high) = self.step_band_linear_gains();
            for (c_idx, &[low, mud, upper_mid, high]) in
                self.scratch.iter().enumerate().take(channels)
            {
                let idx = f_idx * channels + c_idx;
                raw[idx] = g_low * low + g_mud * mud + g_upper_mid * upper_mid + g_high * high;
            }
        }
    }

    /// Updates target band gains from current energy fractions and advances the 4 gain smoothers,
    /// returning `(g_low, g_mud, g_upper_mid, g_high)` in linear amplitude.
    #[inline(always)]
    fn step_band_linear_gains(&mut self) -> (f32, f32, f32, f32) {
        Self::step_band_linear_gains_raw(
            (
                self.e_low,
                self.e_mud,
                self.e_upper_mid,
                self.e_high,
                self.e_total,
            ),
            (
                self.low_max_fraction,
                self.mud_max_fraction,
                self.mid_min_fraction,
                self.high_min_fraction,
                self.high_max_fraction,
            ),
            (
                self.max_low_cut_db,
                self.max_mud_cut_db,
                self.max_mid_boost_db,
                self.max_high_boost_db,
                self.max_high_cut_db,
            ),
            (
                &mut self.low_gain_db,
                &mut self.mud_gain_db,
                &mut self.upper_mid_gain_db,
                &mut self.high_gain_db,
            ),
        )
    }

    #[inline(always)]
    fn step_band_linear_gains_raw(
        (e_low, e_mud, e_upper_mid, e_high, total): (f32, f32, f32, f32, f32),
        (
            low_max_fraction,
            mud_max_fraction,
            mid_min_fraction,
            high_min_fraction,
            high_max_fraction,
        ): (f32, f32, f32, f32, f32),
        (max_low_cut_db, max_mud_cut_db, max_mid_boost_db, max_high_boost_db, max_high_cut_db): (
            f32,
            f32,
            f32,
            f32,
            f32,
        ),
        (low_gain_db, mud_gain_db, upper_mid_gain_db, high_gain_db): (
            &mut ParameterSmoother,
            &mut ParameterSmoother,
            &mut ParameterSmoother,
            &mut ParameterSmoother,
        ),
    ) -> (f32, f32, f32, f32) {
        if total > ENERGY_FLOOR {
            let inv_total = 1.0 / total;
            let f_low = e_low * inv_total;
            let f_mud = e_mud * inv_total;
            let e_mid = e_mud + e_upper_mid;
            let f_mid = e_mid * inv_total;
            let f_high = e_high * inv_total;
            let low_target = if f_low > low_max_fraction {
                Self::band_gain_db(
                    e_low,
                    (total - e_low).max(0.0),
                    low_max_fraction,
                    false,
                    max_low_cut_db,
                )
            } else {
                0.0
            };
            let mud_target = if f_mud > mud_max_fraction {
                Self::band_gain_db(
                    e_mud,
                    (total - e_mud).max(0.0),
                    mud_max_fraction,
                    false,
                    max_mud_cut_db,
                )
            } else {
                0.0
            };
            let upper_mid_target = if f_mid < mid_min_fraction {
                Self::band_gain_db(
                    e_upper_mid.max(ENERGY_FLOOR),
                    (total - e_upper_mid).max(0.0),
                    mid_min_fraction,
                    true,
                    max_mid_boost_db,
                )
            } else {
                0.0
            };
            let high_target = if f_high < high_min_fraction {
                Self::band_gain_db(
                    e_high,
                    (total - e_high).max(0.0),
                    high_min_fraction,
                    true,
                    max_high_boost_db,
                )
            } else if f_high > high_max_fraction {
                Self::band_gain_db(
                    e_high,
                    (total - e_high).max(0.0),
                    high_max_fraction,
                    false,
                    max_high_cut_db,
                )
            } else {
                0.0
            };
            low_gain_db.set_target(low_target);
            mud_gain_db.set_target(mud_target);
            upper_mid_gain_db.set_target(upper_mid_target);
            high_gain_db.set_target(high_target);
        }

        let db_low = low_gain_db.process();
        let db_mud = mud_gain_db.process();
        let db_upper_mid = upper_mid_gain_db.process();
        let db_high = high_gain_db.process();

        let g_low = if db_low == 0.0 {
            1.0
        } else {
            db_to_linear(db_low)
        };
        let g_mud = if db_mud == 0.0 {
            1.0
        } else {
            db_to_linear(db_mud)
        };
        let g_upper_mid = if db_upper_mid == 0.0 {
            1.0
        } else {
            db_to_linear(db_upper_mid)
        };
        let g_high = if db_high == 0.0 {
            1.0
        } else {
            db_to_linear(db_high)
        };
        let norm = if total > ENERGY_FLOOR && (g_low < 1.0 || g_mud < 1.0) {
            let out_power = e_low * g_low * g_low
                + e_mud * g_mud * g_mud
                + e_upper_mid * g_upper_mid * g_upper_mid
                + e_high * g_high * g_high;
            let ratio = (out_power / total).max(0.25);
            if ratio < 1.0 {
                (ratio.fast_log2() * -0.30).fast_exp2().clamp(1.0, 1.50)
            } else {
                1.0
            }
        } else {
            1.0
        };
        (
            g_low * norm,
            g_mud * norm,
            g_upper_mid * norm,
            g_high * norm,
        )
    }
}
