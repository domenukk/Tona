use audio_engine::dsp::microfft_wrapper::{Fft1024, FftImpl};
use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use num_complex::Complex;
use vut::{environment::VutEnvironment, signals::OnChange, widget::Widget};

/// Data represented by the spectrum analyzer.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectrumData {
    /// Frequency band values (0.0 to 100.0).
    pub bands: [f32; 32],
}

impl Default for SpectrumData {
    fn default() -> Self {
        Self { bands: [0.0; 32] }
    }
}

/// State component for the `SpectrumAnalyzer` widget.
#[derive(Component, Debug, Default)]
pub struct SpectrumAnalyzerState {
    /// The current spectrum data.
    pub data: SpectrumData,
    /// Entities for the frequency bars.
    pub bars: Vec<Entity>,
}

/// A spectrum analyzer widget displaying frequency bands.
#[derive(Debug, Default)]
pub struct SpectrumAnalyzer {
    /// The signal entity to bind to for data updates.
    pub bind: Option<Entity>,
}

impl SpectrumAnalyzer {
    /// Real FFT processing implementation for Spectrum Analyzer
    pub fn process_real_fft(input: &mut [f32; 1024]) {
        let mut scratch = [Complex::new(0.0, 0.0); 1024];
        for i in 0..1024 {
            scratch[i] = Complex::new(input[i], 0.0);
        }
        Fft1024::forward(&mut scratch);
        for (dst, c) in input.iter_mut().zip(scratch.iter()) {
            *dst = c.norm();
        }
    }

    /// Creates a new `SpectrumAnalyzer` with default settings.
    #[must_use]
    pub const fn new() -> Self {
        Self { bind: None }
    }

    /// Binds the spectrum analyzer to a signal entity providing `SpectrumData`.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl Widget for SpectrumAnalyzer {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let mut bars = Vec::with_capacity(32);

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexEnd,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.05, 0.05, 0.05)),
            SpectrumAnalyzerState::default(),
        ));

        let widget_entity = cmd.id();

        cmd.with_children(|p| {
            // Spawn a grid of frequency bars
            let num_bars = 32;
            for i in 0..num_bars {
                // Tint bars from green (low freq) to cyan (high freq)
                let hue_shift = i as f32 / num_bars as f32;
                let bar = p
                    .spawn((
                        Node {
                            width: Val::Percent(100.0 / num_bars as f32 - 1.0),
                            height: Val::Percent(0.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.0, 1.0, 0.5 + hue_shift * 0.5, 0.8)),
                    ))
                    .id();
                bars.push(bar);
            }

            // Overlay splitting lines
            p.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(33.0),
                    top: Val::Px(0.0),
                    bottom: Val::Px(0.0),
                    width: Val::Px(2.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.0, 1.0, 1.0, 1.0)), // Neon cyan vertical line
            ));
            p.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(66.0),
                    top: Val::Px(0.0),
                    bottom: Val::Px(0.0),
                    width: Val::Px(2.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.0, 1.0, 1.0, 1.0)), // Neon cyan vertical line
            ));
        });

        // Update the state with the spawned bars
        cmd.insert(SpectrumAnalyzerState {
            data: SpectrumData::default(),
            bars,
        });

        if let Some(sig) = self.bind {
            vut::signals::SignalCommandsExt::observe_signal_scoped(
                &mut cmd.commands(),
                sig,
                widget_entity,
                move |trigger: bevy::prelude::On<OnChange<SpectrumData>>,
                      mut query: Query<&mut SpectrumAnalyzerState>,
                      mut nodes: Query<&mut Node>| {
                    if let Ok(mut state) = query.get_mut(widget_entity) {
                        state.data = trigger.new_value.clone();

                        for (i, &bar_ent) in state.bars.iter().enumerate() {
                            if let Some(&val) = state.data.bands.get(i)
                                && let Ok(mut node) = nodes.get_mut(bar_ent)
                            {
                                node.height = Val::Percent(val);
                            }
                        }
                    }
                },
            );
        }

        widget_entity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_real_fft_writes_magnitudes_into_input() {
        let mut buf = [0.0_f32; 1024];
        for (i, sample) in buf.iter_mut().enumerate() {
            let phase = (i as f32) * core::f32::consts::TAU * 8.0 / 1024.0;
            *sample = phase.sin();
        }
        SpectrumAnalyzer::process_real_fft(&mut buf);
        assert!(
            buf[8] > 200.0,
            "Bin 8 must reflect 8-cycle sine magnitude, got {}",
            buf[8]
        );
        assert!(
            buf[1] < 1.0,
            "Non-resonant bin 1 must stay near zero, got {}",
            buf[1]
        );
    }
}
