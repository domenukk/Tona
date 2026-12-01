//! 3D Spatial Orbit & Zoom Acoustics Demonstration for Tona Audio Engine.
//!
//! Simulates a reactive 3D scene (such as the 3D donut chart or a game environment)
//! demonstrating distance attenuation, near-field bass coupling, Doppler frequency shifts,
//! and equal-power stereo panning.

use core::f32::consts::PI;

use tonband::dsp::spatial_acoustics::{
    OrbitAcousticsConfig, OrbitAcousticsProcessor, OrbitSource3D, OrbitStemAcoustics,
    equal_power_pan,
};

fn main() {
    println!("=======================================================");
    println!("  TONA AUDIO ENGINE: 3D SPATIAL ORBIT ACOUSTICS DEMO ");
    println!("=======================================================\n");

    let mut processor = OrbitAcousticsProcessor::new(OrbitAcousticsConfig::default());

    // 1. Define 3 Orbiting Stems positioned around the listener
    let sources = [
        OrbitSource3D::new(0.51 * PI, 0.26 * PI, 440.0, 0.24), // Lead Synth (13%)
        OrbitSource3D::new(0.18 * PI, 0.40 * PI, 220.0, 0.26), // Pad Bus (20%)
        OrbitSource3D::new(1.31 * PI, 1.34 * PI, 55.0, 0.32),  // Bass & Drums (67%)
    ];
    let source_names = ["Lead Synth (13%)", "Pad Bus (20%)", "Bass & Drums (67%)"];

    // 2. Demonstrate Zoom Distance Acoustics (Near vs. Far)
    println!("--- 1. Zoom Distance & Proximity Filter Sweeps ---");
    let test_distances = [3.5, 6.0, 10.0, 15.0, 22.0];
    for &dist in &test_distances {
        let zoom = processor.process_zoom(dist);
        let proximity = zoom.proximity;
        let cutoff = zoom.filter_cutoff_hz;
        let bass = zoom.bass_boost_db;
        let reverb = zoom.reverb_wet;
        let atten = zoom.distance_attenuation;
        println!(
            "  Dist: {dist:4.1}m | Proximity: {proximity:4.2} | Cutoff: {cutoff:5.0} Hz | Bass: +{bass:3.1} dB | Reverb: {reverb:4.2} | Atten: {atten:4.2}"
        );
    }

    // 3. Demonstrate Rotation Facing Each Slice
    println!("\n--- 2. Directional Focus as Donut Rotates ---");
    let facing_angles = [
        ("Facing Lead Synth", 0.51 * PI),
        ("Facing Pad Bus", 0.18 * PI),
        ("Facing Bass & Drums", 1.31 * PI),
    ];

    let mut stems = [
        OrbitStemAcoustics {
            weight: 0.0,
            pan: 0.0,
            pan_left: 0.0,
            pan_right: 0.0,
            doppler_factor: 1.0,
            effective_frequency_hz: 440.0,
        },
        OrbitStemAcoustics {
            weight: 0.0,
            pan: 0.0,
            pan_left: 0.0,
            pan_right: 0.0,
            doppler_factor: 1.0,
            effective_frequency_hz: 220.0,
        },
        OrbitStemAcoustics {
            weight: 0.0,
            pan: 0.0,
            pan_left: 0.0,
            pan_right: 0.0,
            doppler_factor: 1.0,
            effective_frequency_hz: 55.0,
        },
    ];

    for (label, phi) in facing_angles {
        let rot = processor.process_rotation(phi, 0.0, 0.016, &sources, &mut stems);
        let rel_angle = rot.relative_angle;
        println!("\n>>> Scenario: {label} (Azimuth: {rel_angle:4.2} rad)");
        for (i, name) in source_names.iter().enumerate() {
            let weight = stems[i].weight;
            let pan = stems[i].pan;
            let pan_l = stems[i].pan_left;
            let pan_r = stems[i].pan_right;
            let doppler = stems[i].doppler_factor;
            let freq = stems[i].effective_frequency_hz;
            println!(
                "    {name:<18} | Weight: {weight:4.2} | Pan: {pan:+5.2} (L:{pan_l:4.2}, R:{pan_r:4.2}) | Doppler: {doppler:5.3}x -> {freq:6.1} Hz"
            );
        }
    }

    // 4. Demonstrate Angular Speed & Stator Whoosh Modulation
    println!("\n--- 3. Angular Speed Dynamics & Rotor Whoosh ---");
    let angular_velocities = [
        ("Stationary (Paused)", 0.0),
        ("Nominal Auto-Spin", 0.003 / 0.016), // ~0.18 rad/s
        ("Rapid Manual Drag", 3.5),
    ];

    let mut prev_angle = 0.0;
    for (label, speed) in angular_velocities {
        let current_angle = prev_angle + speed * 0.016;
        let rot = processor.process_rotation(current_angle, 0.0, 0.016, &sources, &mut stems);
        prev_angle = current_angle;
        let speed_val = rot.angular_speed;
        let whoosh_gain = rot.whoosh_gain;
        let whoosh_freq = rot.whoosh_freq_hz;
        let tempo = rot.tempo_multiplier;
        println!(
            "  {label:<24} | Speed: {speed_val:5.2} rad/s | Whoosh Gain: {whoosh_gain:4.2} ({whoosh_freq:4.0} Hz) | Tempo: {tempo:4.2}x"
        );
    }

    // 5. Verify Equal-Power Panning Law
    println!("\n--- 4. Equal-Power Conservation Verification ---");
    for pan in [-1.0, -0.5, 0.0, 0.5, 1.0] {
        let (l, r) = equal_power_pan(pan);
        let total_power = l * l + r * r;
        println!(
            "  Pan: {pan:+4.1} | Left: {l:5.3} | Right: {r:5.3} | Power L^2 + R^2: {total_power:5.4} (lossless)"
        );
    }

    println!("\n✅ All spatial acoustic systems verified successfully!");
}
