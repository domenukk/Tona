use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    fast_math::{FastMathExt, fast_sin_cos_norm, fast_sin_norm},
    graph::{GraphParameterSmoother, ProcessContext},
};

/// 2D Orbital LFO Shapes.
pub const ORBIT_SHAPE_MANUAL: usize = 0;
pub const ORBIT_SHAPE_CIRCLE: usize = 1;
pub const ORBIT_SHAPE_FIGURE8: usize = 2;
pub const ORBIT_SHAPE_LISSAJOUS: usize = 3;
pub const ORBIT_SHAPE_SPIRAL: usize = 4;
pub const ORBIT_SHAPE_RANDOM_WALK: usize = 5;

/// Computes normalized 4-corner equal-power gains `(G_A, G_B, G_C, G_D)` for `(x, y)` in `[-1.0, 1.0]^2`.
///
/// Guarantees exact constant acoustic energy:
/// `G_A^2 + G_B^2 + G_C^2 + G_D^2 == 1.0`.
#[inline]
#[must_use]
pub fn compute_vector_gains(x: f32, y: f32) -> (f32, f32, f32, f32) {
    const QUARTER_TURN_NORM: f32 = 0.25;
    const NR_BASE: f32 = 1.5;
    const NR_HALF: f32 = 0.5;
    let u_norm = f32::midpoint(x.clamp(-1.0, 1.0), 1.0) * QUARTER_TURN_NORM;
    let v_norm = f32::midpoint(y.clamp(-1.0, 1.0), 1.0) * QUARTER_TURN_NORM;

    let (raw_su, raw_cu) = fast_sin_cos_norm(u_norm);
    let inv_u = NR_BASE - NR_HALF * (raw_su * raw_su + raw_cu * raw_cu);
    let (sin_u, cos_u) = (raw_su * inv_u, raw_cu * inv_u);

    let (raw_sv, raw_cv) = fast_sin_cos_norm(v_norm);
    let inv_v = NR_BASE - NR_HALF * (raw_sv * raw_sv + raw_cv * raw_cv);
    let (sin_v, cos_v) = (raw_sv * inv_v, raw_cv * inv_v);

    (cos_u * cos_v, sin_u * cos_v, cos_u * sin_v, sin_u * sin_v)
}

/// 4-Corner Planar Vector Morphing Synthesizer Node.
#[derive(Debug)]
#[audio_node]
#[node(name = "VectorSynth", doc = "docs/modules/vector_synth.md", effect)]
#[inputs(
    in_a(Audio, required, doc = "Input A (Top-Left / [-1, -1])"),
    in_b(Audio, doc = "Input B (Top-Right / [+1, -1])"),
    in_c(Audio, doc = "Input C (Bottom-Left / [-1, +1])"),
    in_d(Audio, doc = "Input D (Bottom-Right / [+1, +1])"),
    pos_x(
        Audio,
        Control,
        default = 0.0,
        min = -1.0,
        max = 1.0,
        doc = "X position coordinate (-1.0 to +1.0)"
    ),
    pos_y(
        Audio,
        Control,
        default = 0.0,
        min = -1.0,
        max = 1.0,
        doc = "Y position coordinate (-1.0 to +1.0)"
    ),
    orbit_shape(
        Control,
        default = 0.0,
        min = 0.0,
        max = 5.0,
        doc = "Orbital LFO shape (0=Manual, 1=Circle, 2=Figure8, 3=Lissajous, 4=Spiral, 5=RandomWalk)"
    ),
    orbit_speed(
        Audio,
        Control,
        default = 1.0,
        min = 0.01,
        max = 50.0,
        unit = "Hz",
        doc = "Orbital LFO speed"
    ),
    orbit_radius(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Orbital LFO radius / depth"
    )
)]
#[outputs(out(Audio, required, doc = "Vector Morph Output"))]
pub struct VectorSynthNode {
    pub pos_x_smoother: GraphParameterSmoother,
    pub pos_y_smoother: GraphParameterSmoother,
    pub orbit_phase: f32,
    pub walk_x: f32,
    pub walk_y: f32,
    pub rng_state: u64,
    pub sample_rate: f32,
}

impl Default for VectorSynthNode {
    fn default() -> Self {
        Self {
            pos_x: 0.0,
            pos_y: 0.0,
            orbit_shape: 0.0,
            orbit_speed: 1.0,
            orbit_radius: 0.5,
            pos_x_smoother: GraphParameterSmoother::new(0.0),
            pos_y_smoother: GraphParameterSmoother::new(0.0),
            orbit_phase: 0.0,
            walk_x: 0.0,
            walk_y: 0.0,
            rng_state: 0x853c_49e6_748f_ea9b,
            sample_rate: 44100.0,
        }
    }
}

impl VectorSynthNode {
    pub const fn reset_impl(&mut self) {
        self.orbit_phase = 0.0;
        self.walk_x = 0.0;
        self.walk_y = 0.0;
        self.pos_x_smoother.reset(self.pos_x);
        self.pos_y_smoother.reset(self.pos_y);
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.pos_x_smoother.set_sample_rate(self.sample_rate);
        self.pos_y_smoother.set_sample_rate(self.sample_rate);
    }

    #[inline]
    fn next_rand(&mut self) -> f32 {
        const LCG_MUL: u64 = 6_364_136_223_846_793_005;
        const LCG_ADD: u64 = 1_442_695_040_888_963_407;
        const INV_U32_HALF: f32 = 2.0 / 4_294_967_296.0;
        self.rng_state = self.rng_state.wrapping_mul(LCG_MUL).wrapping_add(LCG_ADD);
        let x = ((self.rng_state >> 32) as u32) as f32;
        x * INV_U32_HALF - 1.0
    }

    #[inline]
    fn step_orbit_offset(
        &mut self,
        shape: usize,
        speed: f32,
        radius: f32,
        inv_sr: f32,
    ) -> (f32, f32) {
        const FIG8_Y_MULT: f32 = 2.0;
        const FIG8_Y_SCALE: f32 = 0.5;
        const LISSAJOUS_X_MULT: f32 = 3.0;
        const LISSAJOUS_Y_MULT: f32 = 4.0;
        const SPIRAL_PULSES: f32 = 4.0;
        const SPIRAL_BASE_R: f32 = 0.3;
        const SPIRAL_MOD_R: f32 = 0.7;
        const WALK_STEP_SCALE: f32 = 0.05;
        const WALK_LEAK: f32 = 0.999;

        let p = self.orbit_phase;
        let offset = match shape {
            ORBIT_SHAPE_CIRCLE => {
                let (sin_p, cos_p) = fast_sin_cos_norm(p);
                (radius * cos_p, radius * sin_p)
            }
            ORBIT_SHAPE_FIGURE8 => (
                radius * fast_sin_norm(p),
                radius * fast_sin_norm(p * FIG8_Y_MULT) * FIG8_Y_SCALE,
            ),
            ORBIT_SHAPE_LISSAJOUS => (
                radius * fast_sin_norm(p * LISSAJOUS_X_MULT),
                radius * fast_sin_norm(p * LISSAJOUS_Y_MULT),
            ),
            ORBIT_SHAPE_SPIRAL => {
                let p_spiral = p * SPIRAL_PULSES;
                let pulse = SPIRAL_BASE_R + SPIRAL_MOD_R * (p_spiral - p_spiral.fast_floor());
                let r = radius * pulse;
                let (sin_p, cos_p) = fast_sin_cos_norm(p);
                (r * cos_p, r * sin_p)
            }
            ORBIT_SHAPE_RANDOM_WALK => {
                let step_scale = WALK_STEP_SCALE * speed * inv_sr * 48_000.0;
                let leak = libm::powf(WALK_LEAK, inv_sr * 48_000.0);
                let r_step = self.next_rand() * step_scale;
                let r_step_y = self.next_rand() * step_scale;
                let next_x = self.walk_x * leak + r_step;
                let next_y = self.walk_y * leak + r_step_y;
                self.walk_x = if next_x.is_finite() {
                    next_x.clamp(-radius, radius)
                } else {
                    0.0
                };
                self.walk_y = if next_y.is_finite() {
                    next_y.clamp(-radius, radius)
                } else {
                    0.0
                };
                (self.walk_x, self.walk_y)
            }
            _ => (0.0, 0.0),
        };

        if shape != ORBIT_SHAPE_MANUAL {
            self.orbit_phase += speed * inv_sr;
            if !self.orbit_phase.is_finite() {
                self.orbit_phase = 0.0;
            } else if self.orbit_phase >= 1.0 {
                self.orbit_phase -= self.orbit_phase.fast_floor();
            }
        }
        offset
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: VectorSynthNodeInputs,
        outputs: &mut VectorSynthNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const MIN_SAMPLE_RATE_HZ: f32 = 1_000.0;
        const MIN_ORBIT_SPEED_HZ: f32 = 0.01;
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels.max(1);
        if context.sample_rate > 0.0 && (self.sample_rate - context.sample_rate as f32).abs() > 0.1
        {
            self.sample_rate = context.sample_rate as f32;
            self.pos_x_smoother.set_sample_rate(self.sample_rate);
            self.pos_y_smoother.set_sample_rate(self.sample_rate);
        }
        let inv_sr = 1.0 / self.sample_rate.max(MIN_SAMPLE_RATE_HZ);

        self.pos_x_smoother.set_target(inputs.pos_x.base());
        self.pos_y_smoother.set_target(inputs.pos_y.base());

        let shape = inputs.orbit_shape.base().fast_round() as usize;
        let base_speed = inputs.orbit_speed.base().max(MIN_ORBIT_SPEED_HZ);
        let base_radius = inputs.orbit_radius.base().clamp(0.0, 1.0);

        for b in [
            inputs.in_a.as_mut(),
            inputs.in_b.as_mut(),
            inputs.in_c.as_mut(),
            inputs.in_d.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            b.bake_gain();
        }
        let in_a_slice = inputs.in_a.as_ref().map(|b| b.as_raw());
        let in_b_slice = inputs.in_b.as_ref().map(|b| b.as_raw());
        let in_c_slice = inputs.in_c.as_ref().map(|b| b.as_raw());
        let in_d_slice = inputs.in_d.as_ref().map(|b| b.as_raw());

        let pos_x_has_mod = !inputs.pos_x.is_constant();
        let pos_y_has_mod = !inputs.pos_y.is_constant();
        let speed_has_mod = !inputs.orbit_speed.is_constant();
        let radius_has_mod = !inputs.orbit_radius.is_constant();

        let mut out_buffer = pool.get_audio_buffer(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        let manual_static = shape == ORBIT_SHAPE_MANUAL
            && !pos_x_has_mod
            && !pos_y_has_mod
            && self.pos_x_smoother.is_settled()
            && self.pos_y_smoother.is_settled();
        let static_gains = manual_static.then(|| {
            compute_vector_gains(
                inputs.pos_x.base().clamp(-1.0, 1.0),
                inputs.pos_y.base().clamp(-1.0, 1.0),
            )
        });

        for i in 0..frames {
            let (g_a, g_b, g_c, g_d) = if let Some(gains) = static_gains {
                gains
            } else {
                let base_x = self.pos_x_smoother.next_value();
                let raw_x = if pos_x_has_mod {
                    inputs.pos_x.at(i)
                } else {
                    base_x
                };
                let base_y = self.pos_y_smoother.next_value();
                let raw_y = if pos_y_has_mod {
                    inputs.pos_y.at(i)
                } else {
                    base_y
                };
                let speed_raw = if speed_has_mod {
                    inputs.orbit_speed.at(i)
                } else {
                    base_speed
                };
                let speed = if speed_raw.is_finite() {
                    speed_raw.max(MIN_ORBIT_SPEED_HZ)
                } else {
                    MIN_ORBIT_SPEED_HZ
                };
                let radius_raw = if radius_has_mod {
                    inputs.orbit_radius.at(i)
                } else {
                    base_radius
                };
                let radius = if radius_raw.is_finite() {
                    radius_raw.clamp(0.0, 1.0)
                } else {
                    0.0
                };

                let (dx, dy) = self.step_orbit_offset(shape, speed, radius, inv_sr);
                compute_vector_gains((raw_x + dx).clamp(-1.0, 1.0), (raw_y + dy).clamp(-1.0, 1.0))
            };

            for ch in 0..channels {
                let idx = i * channels + ch;
                let a = in_a_slice
                    .and_then(|s| s.get(idx).or_else(|| s.last()))
                    .copied()
                    .unwrap_or(0.0);
                let b = in_b_slice
                    .and_then(|s| s.get(idx).or_else(|| s.last()))
                    .copied()
                    .unwrap_or(0.0);
                let c = in_c_slice
                    .and_then(|s| s.get(idx).or_else(|| s.last()))
                    .copied()
                    .unwrap_or(0.0);
                let d = in_d_slice
                    .and_then(|s| s.get(idx).or_else(|| s.last()))
                    .copied()
                    .unwrap_or(0.0);
                raw_out[idx] = a * g_a + b * g_b + c * g_c + d * g_d;
            }
        }

        for buf in [inputs.in_a, inputs.in_b, inputs.in_c, inputs.in_d]
            .into_iter()
            .flatten()
        {
            pool.return_audio_buffer(buf);
        }
        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_vector_synth_equal_power_sum_across_all_coordinates() {
        let grid_steps = 100;
        for ix in 0..=grid_steps {
            let x = (ix as f32 / grid_steps as f32) * 2.0 - 1.0;
            for iy in 0..=grid_steps {
                let y = (iy as f32 / grid_steps as f32) * 2.0 - 1.0;
                let (ga, gb, gc, gd) = compute_vector_gains(x, y);
                let power_sum = ga * ga + gb * gb + gc * gc + gd * gd;
                assert!(
                    (power_sum - 1.0).abs() < 1e-5,
                    "Equal-power invariant failed at ({x}, {y}): sum={power_sum}"
                );
            }
        }
    }

    #[test]
    fn test_vector_synth_corner_isolation() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        let frames = 64;
        let mut buf_a = pool.get_audio_buffer(frames, 1);
        let mut buf_b = pool.get_audio_buffer(frames, 1);
        let mut buf_c = pool.get_audio_buffer(frames, 1);
        let mut buf_d = pool.get_audio_buffer(frames, 1);

        for i in 0..frames {
            buf_a.as_raw_mut()[i] = 1.0;
            buf_b.as_raw_mut()[i] = 0.5;
            buf_c.as_raw_mut()[i] = 0.25;
            buf_d.as_raw_mut()[i] = 0.125;
        }

        // Test Corner A: (-1.0, -1.0)
        let mut pos_x_a = pool.get_audio_buffer(frames, 1);
        let mut pos_y_a = pool.get_audio_buffer(frames, 1);
        pos_x_a.as_raw_mut().fill(-1.0);
        pos_y_a.as_raw_mut().fill(-1.0);

        let mut node = VectorSynthNode::default();
        let inputs_a = DataBatch::new(vec![
            DataValue::Audio(buf_a.clone()),
            DataValue::Audio(buf_b.clone()),
            DataValue::Audio(buf_c.clone()),
            DataValue::Audio(buf_d.clone()),
            DataValue::Audio(pos_x_a),
            DataValue::Audio(pos_y_a),
            DataValue::Control(ORBIT_SHAPE_MANUAL as f32),
        ]);

        let outputs_a = node.process_buffer(inputs_a, frames, &mut pool, &context);
        let DataValue::Audio(res_a) = &outputs_a[0] else {
            panic!("Expected audio output");
        };
        for &s in res_a.as_raw() {
            assert!((s - 1.0).abs() < 1e-4, "Corner A should pass 1.0, got {s}");
        }

        // Test Corner D: (+1.0, +1.0)
        let mut pos_x_d = pool.get_audio_buffer(frames, 1);
        let mut pos_y_d = pool.get_audio_buffer(frames, 1);
        pos_x_d.as_raw_mut().fill(1.0);
        pos_y_d.as_raw_mut().fill(1.0);

        let mut node_d = VectorSynthNode::default();
        let inputs_d = DataBatch::new(vec![
            DataValue::Audio(buf_a),
            DataValue::Audio(buf_b),
            DataValue::Audio(buf_c),
            DataValue::Audio(buf_d),
            DataValue::Audio(pos_x_d),
            DataValue::Audio(pos_y_d),
            DataValue::Control(ORBIT_SHAPE_MANUAL as f32),
        ]);

        let outputs_d = node_d.process_buffer(inputs_d, frames, &mut pool, &context);
        let DataValue::Audio(res_d) = &outputs_d[0] else {
            panic!("Expected audio output");
        };
        for &s in res_d.as_raw() {
            assert!(
                (s - 0.125).abs() < 1e-4,
                "Corner D should pass 0.125, got {s}"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_vector_synth_empty_input_and_nan_random_walk_do_not_panic_or_poison() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48_000.0, 1, 0);
        let mut node = VectorSynthNode::default();

        // Empty (0-frame) input buffer must not underflow `s.len() - 1`.
        let empty_buf = pool.get_audio_buffer(0, 1);
        let inputs_empty = DataBatch::new(vec![
            DataValue::Audio(empty_buf),
            DataValue::None,
            DataValue::None,
            DataValue::None,
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(ORBIT_SHAPE_RANDOM_WALK as f32),
            DataValue::Control(f32::NAN),
            DataValue::Control(f32::NAN),
        ]);
        let outputs = node.process_buffer(inputs_empty, 16, &mut pool, &context);
        let DataValue::Audio(out_buf) = &outputs[0] else {
            panic!("Expected audio output");
        };
        for &s in out_buf.as_raw() {
            assert!(s.is_finite(), "Output sample must stay finite, got {s}");
        }
        assert!(node.walk_x.is_finite() && node.walk_y.is_finite());
        assert!(node.orbit_phase.is_finite());
        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
