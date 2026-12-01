//! PNG charts of the listening report, so an agent can look at a song it cannot hear:
//! an arrangement map (who is heard where) and a third-octave spectrum over time.

use alloc::{string::String, vec, vec::Vec};
use std::{fs::File, io::BufWriter, path::Path};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use audio_engine::dsp::biquad::{BiquadCoeffs, Df2tBiquadState};

use super::{
    meter::SongMeterGrid,
    notes::PartRole,
    report::ListeningReport,
    session::{ListenError, MixAudio},
};
use crate::stem_export::BEATS_PER_BAR;

/// Monospace font bundled inside the crate, used for chart labels.
const FONT_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/fonts/NotoSansMono-Regular.ttf"
));
const LABEL_PX: f32 = 12.0;
const TITLE_PX: f32 = 14.0;
type Rgb = [u8; 3];
const BACKGROUND: Rgb = [16, 16, 20];
const SILENT_CELL: Rgb = [30, 30, 36];
const UNMEASURED_CELL: Rgb = [90, 90, 96];
const TEXT: Rgb = [225, 225, 230];
const BOUNDARY: Rgb = [235, 235, 240];
/// Inferno-like colour ramp anchors `(position, colour)`.
const RAMP: [(f32, Rgb); 5] = [
    (0.0, [0, 0, 4]),
    (0.25, [87, 16, 110]),
    (0.5, [188, 55, 84]),
    (0.75, [249, 142, 9]),
    (1.0, [252, 255, 164]),
];

// Arrangement map layout.
const LABEL_COLUMN_PX: usize = 150;
const SECTION_ROW_PX: usize = 20;
const LOUDNESS_ROW_PX: usize = 36;
const PART_ROW_PX: usize = 16;
const LEGEND_ROW_PX: usize = 28;
const TARGET_PLOT_WIDTH_PX: usize = 1_100;
const MIN_BAR_PX: usize = 6;
const MAX_BAR_PX: usize = 24;
/// Level range of the arrangement colour ramp (part against the rest, dB).
const LEVEL_FLOOR_DB: f64 = -30.0;
const LEVEL_CEILING_DB: f64 = 6.0;
/// Loudness range of the per-bar loudness strip (LU below the loudest bar).
const LOUDNESS_RANGE_LU: f64 = 24.0;
const ROLE_ORDER: [PartRole; 5] = [
    PartRole::Drums,
    PartRole::Bass,
    PartRole::Harmony,
    PartRole::Melody,
    PartRole::Effects,
];

// Spectrum layout and analysis.
const THIRD_OCTAVES_BELOW_1K: i32 = 16;
const THIRD_OCTAVES_ABOVE_1K: i32 = 13;
const THIRD_OCTAVE_Q: f32 = 4.318;
const REFERENCE_HZ: f32 = 1_000.0;
const THIRDS_PER_OCTAVE: f32 = 3.0;
const MAX_BAND_FRACTION_OF_RATE: f32 = 0.45;
const BAND_ROW_PX: usize = 8;
const SPECTRUM_RANGE_DB: f64 = 60.0;
const MIN_COLUMN_PX: usize = 2;
const MAX_COLUMN_PX: usize = 12;
const FREQUENCY_LABELS_HZ: [f32; 8] = [
    50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0,
];
const POWER_FLOOR: f64 = 1e-20;
const SECONDS_PER_MINUTE: f64 = 60.0;

/// RGB raster with simple drawing helpers.
struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        let mut pixels = vec![0; width * height * 3];
        for pixel in pixels.as_chunks_mut::<3>().0 {
            pixel.copy_from_slice(&BACKGROUND);
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, colour: Rgb) {
        for row in y..(y + h).min(self.height) {
            for column in x..(x + w).min(self.width) {
                let offset = (row * self.width + column) * 3;
                self.pixels[offset..offset + 3].copy_from_slice(&colour);
            }
        }
    }

    fn blend(&mut self, x: i32, y: i32, colour: Rgb, coverage: f32) {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        if x >= self.width || y >= self.height {
            return;
        }
        let offset = (y * self.width + x) * 3;
        let alpha = coverage.clamp(0.0, 1.0);
        for (channel, &target) in self.pixels[offset..offset + 3].iter_mut().zip(&colour) {
            *channel = (f32::from(*channel) * (1.0 - alpha) + f32::from(target) * alpha) as u8;
        }
    }

    fn text(&mut self, font: &FontRef<'_>, x: f32, y: f32, px: f32, colour: Rgb, text: &str) {
        let scale = PxScale::from(px);
        let scaled = font.as_scaled(scale);
        let mut caret = x;
        for character in text.chars() {
            let id = font.glyph_id(character);
            let glyph = id.with_scale_and_position(scale, point(caret, y + scaled.ascent()));
            caret += scaled.h_advance(id);
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, coverage| {
                    self.blend(
                        bounds.min.x as i32 + gx as i32,
                        bounds.min.y as i32 + gy as i32,
                        colour,
                        coverage,
                    );
                });
            }
        }
    }

    fn save(&self, path: &Path) -> Result<(), ListenError> {
        let chart_error = |message: String| ListenError::Chart {
            path: path.to_path_buf(),
            message,
        };
        let file = File::create(path).map_err(|source| ListenError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut encoder =
            png::Encoder::new(BufWriter::new(file), self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| chart_error(err.to_string()))?;
        writer
            .write_image_data(&self.pixels)
            .map_err(|err| chart_error(err.to_string()))?;
        writer.finish().map_err(|err| chart_error(err.to_string()))
    }
}

fn load_font(path: &Path) -> Result<FontRef<'static>, ListenError> {
    FontRef::try_from_slice(FONT_BYTES).map_err(|err| ListenError::Chart {
        path: path.to_path_buf(),
        message: alloc::format!("bundled chart font is invalid: {err}"),
    })
}

/// Colour of `fraction` (0..1) on the ramp.
fn ramp(fraction: f64) -> Rgb {
    let t = fraction.clamp(0.0, 1.0) as f32;
    for pair in RAMP.windows(2) {
        let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
        if t <= t1 {
            let local = (t - t0) / (t1 - t0);
            return core::array::from_fn(|i| {
                (f32::from(c0[i]) + (f32::from(c1[i]) - f32::from(c0[i])) * local) as u8
            });
        }
    }
    RAMP[RAMP.len() - 1].1
}

/// Truncates `text` to the characters that fit `width_px` at `px` (monospace font).
fn fit(text: &str, width_px: usize, px: f32) -> String {
    let advance = px * 0.6;
    let fits = (width_px as f32 / advance).floor() as usize;
    text.chars().take(fits).collect()
}

fn draw_sections(
    canvas: &mut Canvas,
    font: &FontRef<'_>,
    report: &ListeningReport,
    x_of_bar: impl Fn(usize) -> usize,
    top: usize,
) {
    for section in &report.sections {
        let x0 = x_of_bar(section.span.start_bar);
        let x1 = x_of_bar(section.span.end_bar);
        canvas.fill(x0, top, 1, canvas.height - top, BOUNDARY);
        let label = fit(&section.span.name, x1.saturating_sub(x0 + 3), LABEL_PX);
        canvas.text(font, (x0 + 3) as f32, 3.0, LABEL_PX, TEXT, &label);
    }
}

/// Writes the arrangement map: one row per part, one column per bar, colour = level against
/// the rest of the mix; a loudness strip on top.
///
/// # Errors
///
/// Fails when the PNG cannot be written.
pub fn write_arrangement_chart(report: &ListeningReport, path: &Path) -> Result<(), ListenError> {
    let font = load_font(path)?;
    let bars = report.end_bar - report.first_bar;
    let bar_px = (TARGET_PLOT_WIDTH_PX / bars.max(1)).clamp(MIN_BAR_PX, MAX_BAR_PX);
    let mut order: Vec<usize> = (0..report.parts.len()).collect();
    order.sort_by_key(|&i| {
        let role = report.parts[i].role;
        (
            ROLE_ORDER.iter().position(|r| *r == role),
            report.parts[i].id.clone(),
        )
    });
    let plot_top = SECTION_ROW_PX + LOUDNESS_ROW_PX;
    let width = LABEL_COLUMN_PX + bars * bar_px + 1;
    let height = plot_top + order.len() * PART_ROW_PX + LEGEND_ROW_PX;
    let mut canvas = Canvas::new(width, height);
    let x_of_bar = |bar: usize| LABEL_COLUMN_PX + (bar - report.first_bar) * bar_px;

    let loudest = report
        .bars
        .iter()
        .map(|b| b.loudness_lufs)
        .fold(f64::MIN, f64::max);
    for bar in &report.bars {
        let fraction = 1.0 - (loudest - bar.loudness_lufs) / LOUDNESS_RANGE_LU;
        let bar_height = (fraction.clamp(0.0, 1.0) * (LOUDNESS_ROW_PX - 4) as f64) as usize;
        canvas.fill(
            x_of_bar(bar.bar),
            plot_top - 2 - bar_height,
            bar_px.saturating_sub(1).max(1),
            bar_height,
            ramp(fraction),
        );
    }
    canvas.text(
        &font,
        4.0,
        (SECTION_ROW_PX + 8) as f32,
        LABEL_PX,
        TEXT,
        "loudness",
    );

    for (row, &part_index) in order.iter().enumerate() {
        let part = &report.parts[part_index];
        let y = plot_top + row * PART_ROW_PX;
        let label = fit(
            &alloc::format!("{} ({})", part.id, part.role.label()),
            LABEL_COLUMN_PX - 6,
            LABEL_PX,
        );
        canvas.text(&font, 4.0, y as f32 + 1.0, LABEL_PX, TEXT, &label);
        for offset in 0..bars {
            let playing = report.part_bars_playing[part_index][offset];
            let colour = match report.part_bar_levels[part_index][offset] {
                Some(level) => ramp((level - LEVEL_FLOOR_DB) / (LEVEL_CEILING_DB - LEVEL_FLOOR_DB)),
                None if playing => UNMEASURED_CELL,
                None => SILENT_CELL,
            };
            canvas.fill(
                LABEL_COLUMN_PX + offset * bar_px,
                y + 1,
                bar_px.saturating_sub(1).max(1),
                PART_ROW_PX - 2,
                colour,
            );
        }
    }
    draw_sections(&mut canvas, &font, report, x_of_bar, SECTION_ROW_PX);
    draw_level_legend(&mut canvas, &font, height - LEGEND_ROW_PX + 6);
    canvas.save(path)
}

fn draw_level_legend(canvas: &mut Canvas, font: &FontRef<'_>, y: usize) {
    const LEGEND_SWATCH_PX: usize = 200;
    const LEGEND_HEIGHT_PX: usize = 10;
    let x = LABEL_COLUMN_PX;
    for step in 0..LEGEND_SWATCH_PX {
        canvas.fill(
            x + step,
            y,
            1,
            LEGEND_HEIGHT_PX,
            ramp(step as f64 / LEGEND_SWATCH_PX as f64),
        );
    }
    canvas.text(font, 4.0, y as f32 - 2.0, LABEL_PX, TEXT, "part vs rest");
    let caption = alloc::format!(
        "{LEVEL_FLOOR_DB:.0} dB .. {LEVEL_CEILING_DB:+.0} dB   grey: plays, adds nothing measurable"
    );
    canvas.text(
        font,
        (x + LEGEND_SWATCH_PX + 8) as f32,
        y as f32 - 2.0,
        LABEL_PX,
        TEXT,
        &caption,
    );
}

/// Third-octave band filter: two cascaded band-pass sections.
struct ThirdOctave {
    coeffs: BiquadCoeffs,
    stages: [Df2tBiquadState; 2],
}

fn third_octave_centres(sample_rate: f32) -> Vec<f32> {
    (-THIRD_OCTAVES_BELOW_1K..=THIRD_OCTAVES_ABOVE_1K)
        .map(|k| REFERENCE_HZ * 2_f32.powf(k as f32 / THIRDS_PER_OCTAVE))
        .filter(|&centre| centre < sample_rate * MAX_BAND_FRACTION_OF_RATE)
        .collect()
}

/// Mean power per beat (columns) and third-octave band (rows, low to high) of the mix.
fn beat_spectrum(audio: &MixAudio, centres: &[f32], beats: usize) -> Vec<Vec<f64>> {
    let safe_sr = f64::from(audio.sample_rate).max(1.0);
    let inv_sr = 1.0 / safe_sr;
    let frames_per_beat = (SECONDS_PER_MINUTE / audio.bpm.max(1.0) * safe_sr).max(1.0);
    let constant_tempo = audio.tempo_map.is_constant();
    let mut filters: Vec<ThirdOctave> = centres
        .iter()
        .map(|&centre| ThirdOctave {
            coeffs: BiquadCoeffs::bandpass(audio.sample_rate, centre, THIRD_OCTAVE_Q),
            stages: [Df2tBiquadState::new(); 2],
        })
        .collect();
    let mut power = vec![vec![0.0_f64; centres.len()]; beats];
    let mut counts = vec![0_u32; beats];
    for (frame, (&left, &right)) in audio.left.iter().zip(&audio.right).enumerate() {
        let rel_beat = if constant_tempo {
            frame as f64 / frames_per_beat
        } else {
            (audio
                .tempo_map
                .beat_after_duration_secs(audio.start_beat, frame as f64 * inv_sr)
                - audio.start_beat)
                .max(0.0)
        };
        let column = (rel_beat as usize).min(beats.saturating_sub(1));
        let mono = f32::midpoint(left, right);
        counts[column] += 1;
        for (band, filter) in filters.iter_mut().enumerate() {
            let first = filter.stages[0].process(mono, &filter.coeffs);
            let second = filter.stages[1].process(first, &filter.coeffs);
            power[column][band] += f64::from(second * second);
        }
    }
    for (column, count) in power.iter_mut().zip(counts) {
        for value in column.iter_mut() {
            *value /= f64::from(count.max(1));
        }
    }
    power
}

/// Writes a third-octave spectrum of the full mix over time (one column per beat).
///
/// # Errors
///
/// Fails when the PNG cannot be written.
pub fn write_spectrum_chart(
    report: &ListeningReport,
    audio: &MixAudio,
    path: &Path,
) -> Result<(), ListenError> {
    let bars = report.end_bar.saturating_sub(report.first_bar);
    let inferred_bpb = if bars > 0 && report.duration_secs > 0.0 && report.bpm > 0.0 {
        (report.duration_secs * report.bpm) / (SECONDS_PER_MINUTE * bars as f64)
    } else {
        BEATS_PER_BAR
    };
    let grid = SongMeterGrid::uniform(inferred_bpb);
    write_spectrum_chart_with_grid(report, audio, &grid, path)
}

/// Writes a third-octave spectrum of the full mix over time using `grid` for bar positions.
///
/// # Errors
///
/// Fails when the PNG cannot be written.
pub fn write_spectrum_chart_with_grid(
    report: &ListeningReport,
    audio: &MixAudio,
    grid: &SongMeterGrid,
    path: &Path,
) -> Result<(), ListenError> {
    let font = load_font(path)?;
    let centres = third_octave_centres(audio.sample_rate);
    let start_beat = grid.bar_to_beat(report.first_bar);
    let end_beat = grid.bar_to_beat(report.end_bar);
    let beats = (end_beat - start_beat).round().max(1.0) as usize;
    let spectrum = beat_spectrum(audio, &centres, beats.max(1));
    let column_px = (TARGET_PLOT_WIDTH_PX / beats.max(1)).clamp(MIN_COLUMN_PX, MAX_COLUMN_PX);
    let plot_top = SECTION_ROW_PX;
    let width = LABEL_COLUMN_PX + beats * column_px + 1;
    let height = plot_top + centres.len() * BAND_ROW_PX + LEGEND_ROW_PX;
    let mut canvas = Canvas::new(width, height);
    let loudest = spectrum
        .iter()
        .flatten()
        .copied()
        .fold(POWER_FLOOR, f64::max);
    for (column, bands) in spectrum.iter().enumerate() {
        for (band, &value) in bands.iter().enumerate() {
            let below_db = 10.0 * (loudest / value.max(POWER_FLOOR)).log10();
            let y = plot_top + (centres.len() - 1 - band) * BAND_ROW_PX;
            canvas.fill(
                LABEL_COLUMN_PX + column * column_px,
                y,
                column_px,
                BAND_ROW_PX,
                ramp(1.0 - below_db / SPECTRUM_RANGE_DB),
            );
        }
    }
    for label_hz in FREQUENCY_LABELS_HZ {
        let Some(band) = centres
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1 - label_hz).abs().total_cmp(&(b.1 - label_hz).abs()))
            .map(|(band, _)| band)
        else {
            continue;
        };
        let y = plot_top + (centres.len() - 1 - band) * BAND_ROW_PX;
        let label = if label_hz >= REFERENCE_HZ {
            alloc::format!("{:.0}k", label_hz / REFERENCE_HZ)
        } else {
            alloc::format!("{label_hz:.0}")
        };
        canvas.text(
            &font,
            4.0,
            y as f32 - 4.0,
            LABEL_PX,
            TEXT,
            &alloc::format!("{label} Hz"),
        );
    }
    let x_of_bar = |bar: usize| {
        let beat_offset = (grid.bar_to_beat(bar) - start_beat).round().max(0.0) as usize;
        LABEL_COLUMN_PX + beat_offset * column_px
    };
    draw_sections(&mut canvas, &font, report, x_of_bar, SECTION_ROW_PX);
    let caption = alloc::format!(
        "third-octave level per beat, {SPECTRUM_RANGE_DB:.0} dB range (pink noise is flat)"
    );
    canvas.text(
        &font,
        LABEL_COLUMN_PX as f32,
        (height - LEGEND_ROW_PX + 6) as f32,
        TITLE_PX,
        TEXT,
        &caption,
    );
    canvas.save(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_ends_match_anchors_and_clamps() {
        assert_eq!(ramp(0.0), RAMP[0].1);
        assert_eq!(ramp(1.0), RAMP[RAMP.len() - 1].1);
        assert_eq!(ramp(-3.0), RAMP[0].1);
        assert_eq!(ramp(7.0), RAMP[RAMP.len() - 1].1);
    }

    #[test]
    fn third_octaves_span_25_hz_to_20_khz_below_nyquist() {
        let centres = third_octave_centres(44_100.0);
        assert!((centres[0] - 24.8).abs() < 0.1);
        assert!(
            centres
                .iter()
                .all(|&c| c < 44_100.0 * MAX_BAND_FRACTION_OF_RATE)
        );
        assert!(centres.len() >= 29);
    }

    #[test]
    fn bundled_font_loads() {
        assert!(FontRef::try_from_slice(FONT_BYTES).is_ok());
    }
}
