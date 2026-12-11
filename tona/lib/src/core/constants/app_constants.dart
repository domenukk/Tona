import 'package:flutter/material.dart';

import 'server_url_resolver.dart';

export 'neural_amp_constants.dart';

/// Centralized constants for Tona.
///
/// Enforces zero inline magic numbers, zero stringly-typed keys, and calm,
/// understated studio typography with flat divider hierarchy.
abstract final class AppConstants {
  /// Application title displayed in window headers and top bars.
  static const String appTitle = 'Tondaw';

  /// Persistent local storage keys for stable collaborative peer identity across reloads.
  static const String storagePeerIdKey = 'tona.collab.peer_id';
  static const String storagePeerNameKey = 'tona.collab.peer_name';
  static const String storagePeerColorKey = 'tona.collab.peer_color';

  /// Canonical registered proportional UI sans-serif font family.
  static const String uiFontFamily = 'Roboto';

  /// Canonical registered monospace font family across widgets and golden tests (`Track AQ.1`).
  static const String monoFontFamily = 'RobotoMono';

  /// Idle master loudness readout displayed when signal is below the LUFS gate (`<= -69.0 LUFS`).
  static const String idleLufsReadout = '— LUFS';

  /// Canonical default auto-filter cutoff frequency in Hz matching Rust `DEFAULT_AUTO_FILTER_CUTOFF_HZ`.
  static const double defaultAutoFilterCutoffHz = 1200.0;

  /// Canonical HTTP/WebSocket port for local `tona-server` instances.
  static const int defaultServerPort =
      StudioServerUrlResolver.defaultServerPort;

  /// Standard HTTP `Authorization` header name attached to authenticated server calls.
  static const String headerAuthorization = 'Authorization';

  /// Bearer prefix used for `Authorization: Bearer <token>` HTTP headers.
  static const String headerBearerPrefix = 'Bearer ';

  /// Canonical WebSocket/URL query parameter carrying an optional API auth token.
  static const String queryParamAuthToken =
      StudioServerUrlResolver.queryParamAuthToken;

  /// Secondary startup/WebSocket query parameter alias accepted by `tona-server`.
  static const String queryParamToken = StudioServerUrlResolver.queryParamToken;

  /// Preferences label for the optional device-local collaborative server auth token.
  static const String collabAuthTokenFieldLabel = 'Server API Auth Token';

  /// Canonical widget key for the obscured collaborative server auth token `TextFormField`.
  static const ValueKey<String> prefCollabAuthTokenFieldKey = ValueKey<String>(
    'pref_textfield_Server API Auth Token',
  );

  /// Canonical parameter suffixes corresponding to the 7 default automation lanes.
  static const List<String> defaultAutomationLaneParams = <String>[
    'cutoff',
    'res',
    'gain',
    'pan',
    'drive',
    'mix',
    'bpm',
  ];

  static bool isLegacyDefaultServerUrl(String? rawUrl) =>
      StudioServerUrlResolver.isLegacyDefaultServerUrl(rawUrl);

  static String resolveServerBaseUrl({Uri? baseUri}) =>
      StudioServerUrlResolver.resolveServerBaseUrl(baseUri: baseUri);

  static String resolveWsBaseUrl({Uri? baseUri}) =>
      StudioServerUrlResolver.resolveWsBaseUrl(baseUri: baseUri);

  static String resolveEffectiveServerHttpUrl(
    String? configuredUrl, {
    Uri? baseUri,
  }) => StudioServerUrlResolver.resolveEffectiveServerHttpUrl(
    configuredUrl,
    baseUri: baseUri,
  );

  static String resolveEffectiveServerWsUrl(
    String? configuredUrl, {
    Uri? baseUri,
  }) => StudioServerUrlResolver.resolveEffectiveServerWsUrl(
    configuredUrl,
    baseUri: baseUri,
  );

  static String deriveWsBaseUrlFromServerUrl(String rawUrl) =>
      StudioServerUrlResolver.deriveWsBaseUrlFromServerUrl(rawUrl);

  static String resolveInitialServerAuthToken({Uri? baseUri}) =>
      StudioServerUrlResolver.resolveInitialServerAuthToken(baseUri: baseUri);

  static String get defaultServerBaseUrl => resolveServerBaseUrl();
  static String get defaultWsBaseUrl => resolveWsBaseUrl();

  static const double defaultSampleRate = 44100.0;
  static const int telemetryFramesPerTick = 735;
  static const Duration telemetryTickInterval = Duration(milliseconds: 16);
  static const double minTouchTargetSize = 48.0;
  static const double compactPillHeight = 38.0;
  static const double topBarHeight = 56.0;
  static const double arrangementHeaderHeight = 28.0;
  static const double arrangementTrackRowHeight = 56.0;
  static const double visualizerBarHeight = 88.0;
  static const double workbenchTabStripHeight = 46.0;
  static const double autocompleteBarHeight = 36.0;
  static const double inCodeValueRibbonHeight = 76.0;
  static const double coProducerDrawerWidth = 380.0;
  static const double splitViewBreakpointWidth = 980.0;
  static const double dividerThickness = 1.0;
  static const double horizontalPadding = 14.0;
  static const double verticalPadding = 10.0;

  static const List<String> desktopLibrarySearchPaths =
      StudioServerUrlResolver.desktopLibrarySearchPaths;

  /// Canonical display title of the default starter composition.
  static const String defaultStarterProjectName = 'Neon Arcade 1994';

  /// Default starter Tona composition loaded on launch (synchronized with Rust `DEFAULT_INITIAL_SCRIPT`).
  static const String defaultStarterScript = '''
// Neon Arcade 1994 — Slowed 4-on-the-Floor Hypnotic Vaporwave
// 76 BPM, Eb Minor · Hypnotic 4-on-the-floor kick driving deep sidechain pumping
// across lush filtered, phaser/chorus/tape-processed analog chorus pads & dreamy tine keys,
// velvet bloom chimes (zero stab), weeping reverb-drenched VHS poly-lead,
// golden sunset climax strings, modulated cavern hall + shimmer wash, and clean master limiting.

use "stdlib/instruments/keys.tona"

bpm: 76
root: Eb2
scale: #minor
swing: 0.12
seed: 1994
mastering: #vaporwave

// =========================================================================
// 1. HARMONY & SHORT-PASS PATTERNS (Lush Nostalgic Min9 / Maj7 Vaporwave Arc)
// =========================================================================
harmony [Ebm9:1bar  Abm9:1bar  Dbadd9:1bar  Bmaj7:1bar]

macro filter = 0.5 { pad_filter.cutoff: 1.6khz..8khz }
macro space  = 0.5 { lead.ping_pong.mix: 0.16..0.6 }
macro drive  = 0.5 { lead.drive: 1.06..1.7 }
macro pump   = 0.5 { kick.punch: 0.24..0.72 }

// Lush, zero-clash 4-note voicings soaked in nostalgic Maj7 / Min9 yearning
c_ebm9   = <Eb3 Gb3 Bb3 F4>
c_abm9   = <Ab3 B3 Eb4 Gb4>
c_dbadd9 = <F3 Ab3 Db4 Eb4>
c_bmaj7  = <Eb3 Gb3 Bb3 B3>
c_gbmaj7 = <Gb3 Bb3 Db4 F4>
c_bbm7   = <F3 Ab3 Bb3 Db4>

// Upper-register golden sunset harmony voicings for the Climax counter-strings
s_ebm9   = <Eb5 Gb5 Bb5>
s_abm9   = <Ab4 Eb5 Gb5>
s_dbadd9 = <Db5 F5 Ab5>
s_bmaj7  = <B4 Eb5 Gb5>
s_gbmaj7 = <Gb4 Bb4 F5>
s_bbm7   = <Bb4 Db5 F5>

p_pad_intro = [ c_ebm9@0.56:1bar
              | c_bmaj7@0.68:1bar ]

p_pad_8bar = [
              c_ebm9@0.86:1bar
             | c_abm9@0.9:1bar
             | c_dbadd9@0.86:1bar
             | c_bmaj7@0.92:1bar
             | c_bmaj7@0.88:1bar
             | c_dbadd9@0.9:1bar
             | c_gbmaj7@0.94:1bar
             | c_bbm7@0.88:1bar
              ]

p_pad_climax = [
                c_ebm9@0.95:1bar
               | c_abm9@0.98:1bar
               | c_dbadd9@0.94:1bar
               | c_bmaj7@1:1bar
               | c_bmaj7@0.96:1bar
               | c_dbadd9@0.98:1bar
               | c_gbmaj7@1:1bar
               | c_bbm7@0.96:1bar
                ]

p_strings_climax = [
                    s_ebm9@0.8:1bar
                   | s_abm9@0.86:1bar
                   | s_dbadd9@0.82:1bar
                   | s_bmaj7@0.88:1bar
                   | s_bmaj7@0.84:1bar
                   | s_dbadd9@0.88:1bar
                   | s_gbmaj7@0.92:1bar
                   | s_bbm7@0.86:1bar
                    ]

p_pad_submerge = [ c_abm9@0.56:1bar
                 | c_bmaj7@0.62:1bar ]

p_pad_rise = [ c_gbmaj7@0.72:1bar
             | c_bbm7@0.84:1bar   ]

p_pad_fade = [
              c_ebm9@0.72:1bar
             | c_abm9@0.66:1bar
             | c_ebm9@0.58:1bar
             | c_ebm9@0.48:1bar
              ]

// Soft, dreamy electric tine washes — long sustained swells that ride the sidechain pump
p_keys_intro = [
                c_ebm9@0.54:6 _:2
               | c_bmaj7@0.64:6 _:2
                ]/8

p_keys_8bar = [
               c_ebm9@0.82:5 _ c_ebm9@0.62:2
              | c_abm9@0.8:5 _ c_abm9@0.6:2
              | c_dbadd9@0.82:5 _ c_dbadd9@0.62:2
              | c_bmaj7@0.86:5 _ c_bmaj7@0.66:2
              | c_bmaj7@0.82:5 _ c_bmaj7@0.62:2
              | c_dbadd9@0.84:5 _ c_dbadd9@0.64:2
              | c_gbmaj7@0.88:5 _ c_gbmaj7@0.66:2
              | c_bbm7@0.84:5 _ c_bbm7@0.64:2
               ]/8

p_keys_submerge = [
                   c_abm9@0.52:6 _:2
                  | c_bmaj7@0.58:6 _:2
                   ]/8

p_keys_rise = [
               c_gbmaj7@0.68:6 _:2
              | c_bbm7@0.76:5 _:3
               ]/8

p_keys_fade = [
               c_ebm9@0.66:6 _:2
              | c_abm9@0.58:6 _:2
              | c_ebm9@0.5:6 _:2
              | c_ebm9@0.4:6 _:2
               ]/8

humanize: 0.04

// Locked, hypnotic 4-on-the-floor Vaporwave drums (drives massive sidechain pumping!)
p_kick_4x4 = [
              X@0.94 _ _ _  X@0.88 _ _ _  X@0.92 _ _ _  X@0.9 _ _ _
             | X@0.94 _ _ _  X@0.88 _ _ _  X@0.92 _ _ _  X@0.9 _ o@0.46 _
              ]

p_snare_mist = [
                _ _ _ _  X@0.92 _ _ _  _ _ _ _  X@0.95 _ _ _
               | _ _ _ _  X@0.9 _ _ o@0.28  _ _ _ _  X@0.96 _ _ _
                ]

// Crisp-silky vintage cassette offbeat hats & climax ride shimmer
p_hat_c_vibe = [x@0.62 _ x@0.78 _  x@0.6 _ x@0.8 _  x@0.62 _ x@0.76 _  x@0.6 _ x@0.82 o@0.36]
p_hat_o_pump = [_ _ x@0.72 _  _ _ x@0.82 _  _ _ x@0.72 _  _ _ x@0.86 _]
p_ride_glow  = [x@0.64 _ o@0.42 _  x@0.66 _ o@0.44 _  x@0.64 _ o@0.42 _  x@0.7 _ o@0.46 _]
p_crash_4bar = [
                X@0.86 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _
               | _:1bar
               | _:1bar
               | _:1bar
                ]
p_rim_lazy   = [_ _ _ _  _ _ _ o@0.58  _ _ _ _  _ _ o@0.52 _]
p_tom_pickup = [_ _ _ _  _ _ _ _  x@0.72 _ x@0.8 _  X@0.88 _ X@0.94 _]

// Rolling warm analog bass — sustains through each quarter note so sidechain makes it WHOOSH!
p_bass_pump = [1@0.92:2 1@0.86:2  1@0.9:2 8@0.8:2]/8
p_bass_move = [1@0.94:2 1@0.86:2  5@0.88:2 7@0.84:2]/8
p_bass_hold = [1@0.44:4  1@0.4:4]/8

// Soft, slow-blooming melted dream chime (ZERO stab — tender, sparse nostalgic sighs!)
p_dream_bell = [
                _ _ Bb4@0.76:2  Eb5@0.8:2 Db5@0.72:2
                _ _ Gb4@0.7:2  Bb4@0.78:3 _
                ]/8

p_dream_bell_soft = [
                     _ _ Bb4@0.56:2  Eb5@0.62:2 Db5@0.52:2
                     _ _ Gb4@0.52:2  Bb4@0.58:3 _
                     ]/8

p_dream_bell_hi = [
                   _ _ Db5@0.84:2  Eb5@0.9:2 Gb5@0.84:2
                   _ _ Eb5@0.82:2  Db5@0.86:3 _
                   ]/8

// Aching, syrupy, weeping VHS poly-lead (long expressive gliding phrases soaked in reverb)
p_lead_hook = [
               _ Bb4@0.86:2 Db5@0.84->Eb5:4 _
               Gb5@0.9:2 F5@0.82->Eb5:3 Db5@0.76:2 _
              | _ Ab4@0.82:2 Db5@0.86->Eb5:4 _
               Db5@0.86:2 Bb4@0.78->Gb4:4 _:2
              | _ Gb4@0.84:2 B4@0.88->Db5:3 Eb5@0.84:2
               F5@0.9:2 Eb5@0.82->Db5:4 _:2
              | Gb5@0.92:2 F5@0.84 Eb5@0.86:2 Db5@0.78:2 _
               Bb4@0.84:3 Ab4@0.74->Bb4:3 _:2
               ]/8

p_lead_climax = [
                 _ Eb5@0.92:2 Gb5@0.9->Ab5:4 _
                 Gb5@0.94:2 F5@0.86->Eb5:3 Db5@0.82:2 _
                | _ Db5@0.88:2 Eb5@0.92->F5:4 _
                 Eb5@0.9:2 Db5@0.84->Bb4:4 _:2
                | _ B4@0.88:2 Db5@0.9->Eb5:3 Gb5@0.88:2
                 F5@0.94:2 Eb5@0.86->Db5:4 _:2
                | Ab5@0.96:2 Gb5@0.9 F5@0.88:2 Eb5@0.84:2 _
                 Db5@0.88:3 Bb4@0.8->Eb5:4 _
                 ]/8

// =========================================================================
// 2. INSTRUMENTS (Warm 4x4 Kit, Deeply Filtered & Processed VHS Synths)
// =========================================================================
kick = Drum(
    #kick,
    pitch: 46hz,
    punch: 0.48,
    tone: 0.22,
    decay: 280ms,
    analog_drift: 0.2,
    gain: 0.96,
)
    .hpf(32hz)
    .lpf(2.2khz)

snare = Drum(
    #snare,
    pitch: 172hz,
    snap: 0.46,
    tone: 0.4,
    decay: 220ms,
    analog_drift: 0.22,
    gain: 1.05,
)
    .hpf(175hz)
    .eq(
        peak1_freq: 380hz,
        peak1_gain: -2db,
        peak1_q: 1,
        peak2_freq: 3.6khz,
        peak2_gain: 3.4db,
        peak2_q: 0.9,
    )
    .lpf(11.2khz)
    .reverb(
        #gated,
        decay: 0.74,
        rt60: 0.82s,
        high_damping_hz: 7.4khz,
        er_level: 0.36,
        width: 0.78,
        mix: 0.36,
    )

rim = Drum(#rim, pitch: 540hz, tone: 0.32, decay: 75ms, analog_drift: 0.22, gain: 0.86)
    .hpf(360hz)
    .lpf(8.8khz)
    .ping_pong(time: 3/16, feedback: 0.34, damp: 0.56, mix: 0.28)

hat_c = Drum(#hat_closed, tone: 0.44, decay: 60ms, analog_drift: 0.24, gain: 0.96)
    .hpf(3.4khz)
    .eq(high_freq: 8.5khz, high: 3.2db)
    .lpf(14.2khz)

hat_o = Drum(#hat_open, tone: 0.44, decay: 255ms, analog_drift: 0.22, gain: 0.96)
    .hpf(3.6khz)
    .eq(high_freq: 8.5khz, high: 3.4db)
    .lpf(13.8khz)

// Vintage washed shimmer ride & sunset climax crash cymbal
ride = Drum(#ride, tone: 0.42, decay: 380ms, analog_drift: 0.24, gain: 0.62)
    .hpf(4.2khz)
    .lpf(12.2khz)

crash = Drum(#crash, tone: 0.45, decay: 1.4s, analog_drift: 0.2, gain: 0.72)
    .hpf(1.4khz)
    .lpf(11.5khz)

tom_fill = Drum(#tom, pitch: 100hz, tone: 0.28, decay: 310ms, gain: 0.92)
    .hpf(68hz)
    .lpf(5.4khz)
    .reverb(#gated, decay: 0.74, rt60: 0.82s, high_damping_hz: 5.2khz, width: 0.78, mix: 0.34)

// Warm, deep, velvety pumping analog poly-bass
warm_bass = PolySynth(
    voices: 2,
    mode: #legato,
    glide: 35ms,
    waveform: #saw,
    waveform_secondary: #triangle,
    osc_mix: 0.4,
    unison: 0.26,
    osc_detune: 0.08,
    slop: 0.32,
    filter_type: #ladder24,
    drive: 1.32,
    cutoff: 620hz,
    res: 0.22,
    filter_env_amount: 16,
    filter_attack: 12ms,
    filter_decay: 260ms,
    filter_sustain: 0.46,
    attack: 14ms,
    decay: 360ms,
    sustain: 0.76,
    release: 180ms,
    keyboard_pan: 0,
    gain: 0.84,
)
    .hpf(36hz)
    .eq(
        low_freq: 84hz,
        low: 1.6db,
        peak1_freq: 310hz,
        peak1_gain: -3.6db,
        peak1_q: 1.1,
        peak2_freq: 1khz,
        peak2_gain: 1.6db,
        peak2_q: 1,
    )
    .lpf(2.6khz)
    .tape(drive: 1.24, tone: 6.4khz, head_bump: 0.26, mix: 0.5)
    .mono_maker(135hz)

// Thick, deeply processed VHS analog chorus pad — wider upstream bandwidth so music_filter paints true macro blooms!
pad_lfo    = Lfo(rate: 0.14hz, shape: #sine)
pad_filter = LadderFilter(cutoff: 6.2khz, res: 0.35, drive: 1.24, bass_comp: 0.56)

pad = PolySynth(
    voices: 8,
    waveform: #saw,
    waveform_secondary: #triangle,
    osc_mix: 0.38,
    unison: 0.62,
    osc_detune: 0.15,
    slop: 0.48,
    filter_type: #ladder24,
    drive: 1.28,
    cutoff: 6.8khz,
    res: 0.16,
    attack: 340ms,
    decay: 1.4s,
    sustain: 0.84,
    release: 1.85s,
    vibrato_rate: 0.45,
    vibrato_depth: 0.05,
    keyboard_pan: 0.14,
    gain: 0.78,
)
    .hpf(190hz)
    .eq(peak1_freq: 350hz, peak1_gain: -3.8db, peak1_q: 1.1, high_freq: 5.5khz, high: 2.6db)
    .phaser(rate: 0.19hz, depth: 0.46, feedback: 0.36, stages: 6, mix: 0.32)
    .chorus(#ensemble, rate: 0.42hz, depth: 0.56, warmth: 0.68, mix: 0.44)
    .stereo_imager(width: 0.86, haas_ms: 0ms, freq_width: 0)

// Soaring golden sunset analog synth-strings/brass harmony layer (enters ONLY on Sunset Climax!)
climax_strings = PolySynth(
    voices: 6,
    waveform: #saw,
    waveform_secondary: #triangle,
    osc_mix: 0.32,
    unison: 0.72,
    osc_detune: 0.18,
    slop: 0.46,
    filter_type: #ladder24,
    drive: 1.32,
    cutoff: 7.4khz,
    res: 0.2,
    attack: 420ms,
    decay: 1.5s,
    sustain: 0.86,
    release: 1.8s,
    vibrato_rate: 3.8,
    vibrato_depth: 0.06,
    keyboard_pan: 0.24,
    gain: 0.64,
)
    .hpf(360hz)
    .eq(high_freq: 4.2khz, high: 3.4db)
    .chorus(#ensemble, rate: 0.52hz, depth: 0.6, warmth: 0.68, mix: 0.5)
    .stereo_imager(width: 0.92, haas_ms: 0ms, freq_width: 0)

// Soft, mellowed, dreamy vintage tine piano chords (soft 32ms bloom, zero stab, warm sheen!)
keys = TinePiano(
    cutoff: 3.6khz,
    attack: 32ms,
    decay: 1.6s,
    sustain: 0.48,
    release: 1.35s,
    slop: 0.46,
    vel_to_cutoff: 12,
    keyboard_pan: 0.2,
    gain: 1.48,
)
    .hpf(220hz)
    .eq(peak1_freq: 340hz, peak1_gain: -3.4db, peak1_q: 1.1, high_freq: 4.5khz, high: 2.6db)
    .lpf(8.8khz)
    .phaser(rate: 0.24hz, depth: 0.32, feedback: 0.28, stages: 4, mix: 0.24)
    .chorus(#ensemble, rate: 0.5hz, depth: 0.52, warmth: 0.66, mix: 0.42)
    .ping_pong(time: 3/16, feedback: 0.36, damp: 0.58, mix: 0.28)
    .stereo_imager(width: 0.88, haas_ms: 0ms, freq_width: 0)

// Soft, slow-blooming melted velvet dream bell-pad (ZERO percussive stab!)
dream_bell = PolySynth(
    voices: 4,
    waveform: #sine,
    waveform_secondary: #triangle,
    osc_mix: 0.36,
    unison: 0.34,
    osc_detune: 0.11,
    slop: 0.46,
    filter_type: #ladder24,
    cutoff: 2.4khz,
    res: 0.14,
    attack: 72ms,
    decay: 1.15s,
    sustain: 0.28,
    release: 1.65s,
    vibrato_rate: 4.1,
    vibrato_depth: 0.08,
    vibrato_delay: 180ms,
    keyboard_pan: 0.16,
    gain: 1.38,
)
    .hpf(320hz)
    .lpf(6.4khz)
    .chorus(#ensemble, rate: 0.48hz, depth: 0.54, warmth: 0.68, mix: 0.44)
    .ping_pong(time: 3/8, feedback: 0.46, damp: 0.62, mix: 0.42)

// Weeping, syrupy, rich VHS poly-lead (warmer lower-mids + dedicated gentler sidechain!)
lead = PolySynth(
    voices: 2,
    mode: #legato,
    glide: 118ms,
    waveform: #saw,
    waveform_secondary: #triangle,
    osc_mix: 0.48,
    unison: 0.52,
    osc_detune: 0.13,
    slop: 0.48,
    filter_type: #ladder24,
    drive: 1.38,
    cutoff: 3khz,
    res: 0.22,
    filter_env_amount: 14,
    filter_attack: 65ms,
    filter_decay: 800ms,
    filter_sustain: 0.56,
    attack: 62ms,
    decay: 850ms,
    sustain: 0.78,
    release: 1.15s,
    vibrato_rate: 4.3,
    vibrato_depth: 0.12,
    vibrato_delay: 220ms,
    vel_to_cutoff: 12,
    keyboard_pan: 0,
    gain: 0.98,
)
    .hpf(220hz)
    .eq(
        peak1_freq: 420hz,
        peak1_gain: -1.4db,
        peak1_q: 1,
        peak2_freq: 2.9khz,
        peak2_gain: 3.2db,
        peak2_q: 0.85,
    )
    .lpf(9.4khz)
    .phaser(rate: 0.28hz, depth: 0.26, feedback: 0.24, stages: 4, mix: 0.2)
    .chorus(#ensemble, rate: 0.54hz, depth: 0.54, warmth: 0.64, mix: 0.42)
    .ping_pong(time: 3/8, feedback: 0.46, damp: 0.58, mix: 0.38)
    .mod_effect(mode: 2, time: 10ms, depth: 2.1ms, rate: 0.38hz, mix: 1)
    .tape(drive: 1.24, tone: 11.5khz, head_bump: 0.22, mix: 0.55)

// Lush stereo filtered VHS tape-wind swell for the break-to-climax tension climb!
riser_filter = LadderFilter(cutoff: 380hz, res: 0.55, drive: 1.15, bass_comp: 0.4)
riser = Noise(#pink, attack: 600ms, release: 350ms, width: 0.65, gain: 0.65)
    .hpf(320hz)
    .lpf(7.8khz)
    .chorus(#ensemble, rate: 0.6hz, depth: 0.5, warmth: 0.55, mix: 0.4)

// Warm, dusty 33⅓ RPM vinyl crackle (cozy analog air without harsh hiss)
vinyl = Noise(#crackle, attack: 420ms, release: 1.5s, width: 0.32, gain: 0.54)
    .hpf(420hz)
    .lpf(16khz)

// =========================================================================
// 3. BUSES, VHS TAPE PROCESSING, CAVERN REVERB, DEEP SIDECHAIN & ARC TRIMS
// =========================================================================
drums_bus = Bus()
    .eq(
        low_freq: 64hz,
        low: 0.8db,
        peak1_freq: 340hz,
        peak1_gain: -2.4db,
        peak1_q: 1.1,
        high_freq: 8khz,
        high: 2.4db,
    )
    .tape(drive: 1.14, tone: 14.5khz, head_bump: 0.18, mix: 0.3)
    .comp(threshold: -15db, ratio: 2.2, attack: 12ms, release: 95ms, makeup: 0.8db)

// Unified VHS / cassette chord, keys & climax strings bus
tape_music = Bus()
    .mod_effect(mode: 2, time: 11ms, depth: 2.3ms, rate: 0.38hz, mix: 1)
    .mod_effect(mode: 2, time: 4ms, depth: 0.15ms, rate: 5.2hz, mix: 1)
    .lo_fi_deck(head_bump: 0.28, azimuth: 0.24, dropouts: 0.02, crackle: 0.025, pops: 0, wear: 0.18)
    .tape(drive: 1.28, tone: 13.5khz, head_bump: 0.22, crackle: 0, mix: 0.62)
    .eq(peak1_freq: 330hz, peak1_gain: -3.2db, peak1_q: 1, high_freq: 4khz, high: 6db)

// Dynamic warm resonant low-pass filter on the chord/keys/strings bus
music_filter = LadderFilter(cutoff: 2.8khz, res: 0.34, drive: 1.14, bass_comp: 0.55)

// HUGE dreamy modulated VHS hall reverb (5.0s RT60, warm velvety air, phase-positive width!)
vapor_hall = Bus()
    .hpf(260hz)
    .lpf(8.4khz)
    .reverb(
        #hall,
        decay: 0.88,
        rt60: 5s,
        size: 1.68,
        pre_delay: 28ms,
        damp: 0.44,
        high_damping_hz: 6.8khz,
        low_rt60_mult: 0.55,
        mod_rate: 0.4hz,
        mod_depth: 8,
        er_level: 0.22,
        width: 0.86,
        mix: 1,
    )
    .tape(drive: 1.14, tone: 10.8khz, head_bump: 0.14, mix: 0.35)

// Ethereal filtered octave shimmer mist layered softly into the hall wash
vapor_shimmer = Bus()
    .hpf(420hz)
    .lpf(7.6khz)
    .shimmer(size: 0.86, shimmer: 0.38, mix: 1)

// HEAVY, unmistakable 4-on-the-floor sidechain pumping compressors!
music_sc = Compressor(
    thresh: -32db,
    ratio: 12,
    attack: 1.5ms,
    release: 295ms,
    knee: 3db,
    detection_mode: #peak,
    lookahead: 3ms,
    range: 14db,
    makeup: 0db,
)
verb_sc = Compressor(
    thresh: -34db,
    ratio: 14,
    attack: 1.5ms,
    release: 340ms,
    knee: 2db,
    detection_mode: #peak,
    lookahead: 3ms,
    range: 18db,
    makeup: 0db,
)
lead_sc = Compressor(
    thresh: -28db,
    ratio: 5.5,
    attack: 2ms,
    release: 250ms,
    knee: 4db,
    detection_mode: #peak,
    lookahead: 3ms,
    range: 7db,
    makeup: 0db,
)
bass_sc = Compressor(
    thresh: -31db,
    ratio: 11,
    attack: 1ms,
    release: 245ms,
    knee: 2db,
    detection_mode: #peak,
    lookahead: 3ms,
    range: 15db,
    makeup: 0db,
)

// Precision macro-dynamic automation trims (hushed Intro/Break -> explosive Sunset Climax -> smooth melt!)
music_trim = Amplifier(gain: 1)
verb_trim  = Amplifier(gain: 1)
lead_trim  = Amplifier(gain: 1)
bass_trim  = Amplifier(gain: 1)
vinyl_trim = Amplifier(gain: 1)
riser_trim = Amplifier(gain: 0)

// Clean master tape glue -> MasterBus with strict -1.6 dBTP true-peak limiting
master_bus = Bus()
    .eq(high_freq: 5khz, high: 5.2db)
    .tape(drive: 1.1, tone: 16.5khz, head_bump: 0.14, crackle: 0, mix: 0.3)

master = MasterBus(
    preset: #transparent,
    loudness_off: 1,
    comp_thresh: -15db,
    comp_ratio: 1.65,
    comp_attack: 18ms,
    comp_release: 145ms,
    comp_makeup: 1.1db,
    mono_crossover: 120hz,
    mono_width: 1.06,
    limiter_ceiling: -1.6db,
    maximizer_ceiling: -1.6db,
)

pad_lfo * 850hz -> pad_filter.cutoff

// Signal Graph Routing (Explicit inline sidechains — ZERO un-ducked parallel leaks!)
kick, snare, rim, hat_c, hat_o, ride, crash, tom_fill -> drums_bus
crash -> vapor_hall * 0.55

pad -> pad_filter -> tape_music
keys, dream_bell, climax_strings -> tape_music

// Generous drenched reverb & shimmer sends for deep nostalgic atmosphere
pad -> vapor_hall * 0.78
keys -> vapor_hall * 0.62
dream_bell -> vapor_hall * 0.85
climax_strings -> vapor_hall * 0.88
lead -> vapor_hall * 0.78

pad -> vapor_shimmer * 0.28
dream_bell -> vapor_shimmer * 0.34
climax_strings -> vapor_shimmer * 0.42
lead -> vapor_shimmer * 0.28
vapor_shimmer -> vapor_hall

riser -> riser_filter -> riser_trim -> master_bus
riser_trim -> vapor_hall * 0.55

// 4-on-the-floor kick drives ALL four sidechain compressors!
kick -> music_sc.sidechain
kick -> verb_sc.sidechain
kick -> lead_sc.sidechain
kick -> bass_sc.sidechain

tape_music -> music_filter -> music_sc -> music_trim -> master_bus
lead -> lead_sc -> lead_trim -> master_bus
vapor_hall -> verb_sc -> verb_trim -> master_bus
warm_bass -> bass_sc -> bass_trim -> master_bus
vinyl -> vinyl_trim -> master_bus
drums_bus -> master_bus
master_bus -> master

// =========================================================================
// 4. MIX LEVELS (Instrument strips only — pre-sidechain buses stay 100% wet!)
// =========================================================================
mix {
    kick            0.2db
    snare           2.2db
    rim             -0.6db  pan: 0.22
    hat_c           1.2db   pan: -0.18
    hat_o           1.6db   pan: 0.2
    ride            -0.4db  pan: -0.24
    crash           -0.8db  pan: 0.16
    tom_fill        -0.4db
    warm_bass       -0.8db
    pad             2db
    climax_strings  1.6db   pan: 0.08
    keys            1.2db   pan: -0.18
    dream_bell      -1.2db  pan: 0.2
    lead            2.2db   pan: -0.03
    riser           0.4db
    vinyl           -2.2db
}

// =========================================================================
// 5. ARRANGEMENT (34 BARS @ 76 BPM ≈ 1:47 — True Dynamic Arc + Golden Climax!)
// =========================================================================
// Bars 1-2 (~6.3s): Genuinely hushed underwater VHS bloom -> misty tom pickup into Groove 1
#vhs_intro 2bars {
    harmony    [Ebm9:1bar  Bmaj7:1bar]
    music_filter.cutoff 4.8khz -> 8.2khz over 2bars #exp
    music_trim.gain     0.42 -> 0.64 over 2bars #exp
    verb_trim.gain      0.46 -> 0.68 over 2bars #exp
    vinyl_trim.gain     0.72 -> 0.85 over 2bars #exp
    riser_trim.gain     = 0
    vinyl      [C3@0.7:2bars]
    pad        p_pad_intro
    keys       p_keys_intro
    dream_bell p_dream_bell_soft
    last(1bar) {
        tom_fill p_tom_pickup
        snare    [_ _ _ _  _ _ _ _  _ _ _ _  _ _ X@0.82 _]
    }
}

// Bars 3-10: Warm, hypnotic 4-on-the-floor kick + DEEP sidechain pumping!
#pump_groove 8bars {
    harmony    [ Ebm9:1bar  Abm9:1bar  Dbadd9:1bar  Bmaj7:1bar  Bmaj7:1bar  Dbadd9:1bar  Gbmaj7:1bar
                 Bbm7:1bar ]
    music_filter.cutoff 4.2khz -> 5.8khz over 8bars #exp
    music_trim.gain     = 0.88
    verb_trim.gain      = 0.86
    bass_trim.gain      = 0.96
    vinyl_trim.gain     = 0.8
    riser_trim.gain     = 0
    vinyl      [C3@0.54:8bars]
    kick       p_kick_4x4 * 4
    snare      p_snare_mist * 4
    hat_c      p_hat_c_vibe * 8
    hat_o      p_hat_o_pump * 8
    warm_bass.follow(harmony, p_bass_pump * 8)
    pad        p_pad_8bar
    keys       p_keys_8bar
    dream_bell p_dream_bell * 4
    last(1bar) {
        tom_fill [_ _ _ _  _ _ _ _  _ _ x@0.72 _  X@0.86 _ _ _]
    }
}

// Bars 11-18: Chorus 1 — filter opens wider, weeping VHS lead glides warmly over the pumping wash!
#neon_hook 8bars {
    harmony    [ Ebm9:1bar  Abm9:1bar  Dbadd9:1bar  Bmaj7:1bar  Bmaj7:1bar  Dbadd9:1bar  Gbmaj7:1bar
                 Bbm7:1bar ]
    music_filter.cutoff 3.2khz -> 4.6khz over 8bars #exp
    music_trim.gain     = 0.96
    verb_trim.gain      = 0.94
    lead_trim.gain      = 0.92
    bass_trim.gain      = 0.98
    vinyl_trim.gain     = 0.78
    riser_trim.gain     = 0
    vinyl      [C3@0.52:8bars]
    kick       p_kick_4x4 * 4
    snare      p_snare_mist * 4
    rim        p_rim_lazy * 8
    hat_c      p_hat_c_vibe * 8
    hat_o      p_hat_o_pump * 8
    warm_bass.follow(harmony, p_bass_move * 8)
    pad        p_pad_8bar
    keys       p_keys_8bar
    dream_bell p_dream_bell * 4
    lead       p_lead_hook
}

// Bars 19-20 (~6.3s): Genuinely hushed, deeply submerged underwater trance!
#underwater_submerge 2bars {
    harmony    [Abm9:1bar  Bmaj7:1bar]
    music_filter.cutoff 480hz -> 600hz over 2bars #exp
    music_trim.gain     0.4 -> 0.46 over 2bars #exp
    verb_trim.gain      0.44 -> 0.52 over 2bars #exp
    bass_trim.gain      = 0.52
    vinyl_trim.gain     = 0.85
    riser_trim.gain     = 0
    vinyl      [C3@0.72:2bars]
    warm_bass.follow(harmony, p_bass_hold * 2)
    pad        p_pad_submerge
    keys       p_keys_submerge
    dream_bell p_dream_bell_soft
}

// Bars 21-22 (~6.3s): Thrilling tension climb — stereo tape-wind riser + filter sweep -> 1-beat inhale!
#underwater_rise 2bars {
    harmony    [Gbmaj7:1bar  Bbm7:1bar]
    music_filter.cutoff 620hz -> 6.8khz over 2bars #exp
    riser_filter.cutoff 380hz -> 6.8khz over 2bars #exp
    riser_trim.gain     0.05 -> 0.58 over 2bars #exp
    music_trim.gain     0.46 -> 0.82 over 2bars #exp
    verb_trim.gain      0.52 -> 0.88 over 2bars #exp
    bass_trim.gain      0.54 -> 0.82 over 2bars #exp
    vinyl_trim.gain     = 0.82
    vinyl      [C3@0.68:2bars]
    riser      [C3@0.9:2bars]
    warm_bass.follow(
        harmony,
        [ 1@0.48:4 1@0.54:4
        | 1@0.6:6  _:2      ]/8,
    )
    pad        p_pad_rise
    keys       p_keys_rise
    dream_bell p_dream_bell_soft
    last(1bar) {
        tom_fill [_ _ _ _  _ _ _ _  x@0.74 _ x@0.82 _  _ _ _ _]
        snare    [_ _ _ _  x@0.76 _ _ _  _ _ _ _  X@0.96 _ _ _]
    }
}

// Bars 23-30: GOLDEN SUNSET CLIMAX — widest filter, soaring harmony strings, vintage crash & ride, peak loudness!
#sunset_climax 8bars {
    harmony        [ Ebm9:1bar  Abm9:1bar  Dbadd9:1bar  Bmaj7:1bar  Bmaj7:1bar  Dbadd9:1bar
                     Gbmaj7:1bar  Bbm7:1bar ]
    music_filter.cutoff 6.4khz -> 10.2khz over 8bars #exp
    music_trim.gain     = 1.22
    verb_trim.gain      = 1.16
    lead_trim.gain      = 1.14
    bass_trim.gain      = 1.1
    vinyl_trim.gain     = 0.82
    riser_trim.gain     = 0
    vinyl          [C3@0.56:8bars]
    kick           p_kick_4x4 * 4
    snare          p_snare_mist * 4
    rim            p_rim_lazy * 8
    hat_c          p_hat_c_vibe * 8
    hat_o          p_hat_o_pump * 8
    ride           p_ride_glow * 8
    crash          p_crash_4bar * 2
    warm_bass.follow(harmony, p_bass_pump * 8)
    pad            p_pad_climax
    climax_strings p_strings_climax
    keys           p_keys_8bar
    dream_bell     p_dream_bell_hi * 4
    lead           p_lead_climax
}

// Bars 31-34: Continuous exponential cassette fadeout — clean bar-1 drum exit, zero plateau, melts to <-70 dBFS!
#cassette_fade 4bars {
    music_filter.cutoff 5khz -> 340hz over 4bars #exp
    music_trim.gain     0.95 -> 0.0001 over 4bars #exp
    verb_trim.gain      0.95 -> 0.0001 over 4bars #exp
    lead_trim.gain      0.8 -> 0.0001 over 4bars #exp
    bass_trim.gain      0.85 -> 0.0001 over 4bars #exp
    vinyl_trim.gain     0.78 -> 0.0001 over 4bars #exp
    riser_trim.gain     = 0
    vinyl      [C3@0.68:4bars]
    kick       [ X@0.82 _ _ _  X@0.72 _ _ _  X@0.62 _ _ _  X@0.52 _ _ _
               | _      _ _ _  _      _ _ _  _      _ _ _  _      _ _ _
               | _      _ _ _  _      _ _ _  _      _ _ _  _      _ _ _
               | _      _ _ _  _      _ _ _  _      _ _ _  _      _ _ _ ]
    snare      [ _ _ _ _  x@0.64 _ _ _  _ _ _ _  x@0.5 _ _ _
               | _ _ _ _  _      _ _ _  _ _ _ _  _     _ _ _
               | _ _ _ _  _      _ _ _  _ _ _ _  _     _ _ _
               | _ _ _ _  _      _ _ _  _ _ _ _  _     _ _ _ ]
    warm_bass.follow(
        harmony,
        [ 1@0.68:2 1@0.58:2  1@0.5:2 8@0.42:2
        | 1@0.42:4  _ _ _ _
        | _ _ _ _  _ _ _ _
        | _ _ _ _  _ _ _ _ ]/8,
    )
    pad        p_pad_fade
    keys       p_keys_fade
    dream_bell [
                _ _ Bb4@0.62:2  Eb5@0.66:2 Db5@0.54:2
               | _ _ Gb4@0.48:2  Bb4@0.5:3 _
               | _ _ Eb4@0.38:4 _ _
               | _ _ _ _  _ _ _ _
                ]/8
}

song {
    #vhs_intro
    #pump_groove
    #neon_hook
    #underwater_submerge
    #underwater_rise
    #sunset_climax
    #cassette_fade
}
''';

  /// Truly empty starting song (`New Song`) with zero pre-filled tracks or patterns.
  static const String emptySongScript = '''
bpm: 120
root: C3
scale: #minor

#main 4bars {
}

song {
    #main
}
''';

  static const String blankStudioSetScript = '''
bpm: 124
root: A2
scale: #minor

kick   = Drum(#kick, punch: 0.58, gain: 0.76)
clap   = Drum(#clap, gain: 0.62).reverb(mode: #plate, mix: 0.24)
hat    = Drum(#hat_closed, brightness: 8.8khz, decay: 75ms, gain: 0.65)
bass   = PolySynth(waveform: #saw, cutoff: 260hz, res: 0.22, drive: 0.18, gain: 0.64).compress(sidechain: kick, ratio: 4, thresh: -18db)
chords = PolySynth(waveform: #tine, cutoff: 3.6khz, attack: 12ms, decay: 650ms, sustain: 0.45, release: 420ms, gain: 0.58).chorus(mode: #ensemble, mix: 0.30)
lead   = PolySynth(waveform: #supersaw, unison: 0.65, detune: 0.10, cutoff: 6.5khz, attack: 10ms, decay: 260ms, sustain: 0.50, release: 280ms, gain: 0.56).delay(time: 0.375, feedback: 0.32, mix: 0.22).reverb(mode: #hall, mix: 0.24)

#loop 4bars {
    kick   [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    clap   [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    hat    [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    bass   [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    chords [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    lead   [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}

song {
    #loop
}
''';

  static const Color workbenchBackground = Color(0xFF161618);
  static const Color canvasSurface = Color(0xFF1E1E22);
  static const Color toolbarSurface = Color(0xFF242429);
  static const Color interactiveSurface = Color(0xFF2D2D34);
  static const Color activeSurface = Color(0xFF383841);
  static const Color subtleDivider = Color(0xFF2A2A31);
  static const Color primaryText = Color(0xFFF3F0EA);
  static const Color secondaryText = Color(0xFFC7C2B8);
  static const Color mutedText = Color(0xFF9B968D);
  static const Color accentCyan = Color(0xFF5BC0EB);
  static const Color accentAmber = Color(0xFFF4B942);
  static const Color accentTeal = Color(0xFF38D399);
  static const Color accentLavender = Color(0xFFB692F6);
  static const Color accentRose = Color(0xFFF06A54);
  static const Color accentCoral = accentRose;
  static const Color statusGreen = Color(0xFF38D399);
  static const Color statusWarning = Color(0xFFF4B942);
  static const Color statusError = Color(0xFFF06A54);

  static const Key playPauseButtonKey = Key('studio_play_pause_button');
  static const Key stopButtonKey = Key('studio_stop_button');
  static const Key evaluateButtonKey = Key('studio_evaluate_button');
  static const Key formatCodeButtonKey = Key('studio_format_code_button');
  static const Key presetSelectorPillKey = Key('studio_preset_selector_pill');
  static const Key sessionHashPillKey = Key('studio_session_hash_pill');
  static const Key toggleCoProducerButtonKey = Key(
    'studio_toggle_inspector_drawer_button',
  );
  static const Key statusBannerStripKey = Key('studio_status_banner_strip');
  static const Key codeEditorTextFieldKey = Key(
    'studio_code_editor_text_field',
  );
  static const Key inCodeValueRibbonKey = Key('studio_in_code_value_ribbon');
  static const Key inCodeFilterToggleKey = Key('studio_in_code_filter_toggle');
  static const Key touchAutocompleteBarKey = Key(
    'studio_touch_autocomplete_bar',
  );
  static const Key liveVisualizerBarKey = Key('studio_live_visualizer_bar');
  static const Key pianoRollCanvasKey = Key('studio_piano_roll_canvas');
  static const Key scaleLockToggleKey = Key('studio_scale_lock_toggle');
  static const Key velocityLaneCanvasKey = Key('studio_velocity_lane_canvas');
  static const Key drumMatrixGridKey = Key('studio_drum_matrix_grid');
  static const Key sectionArrangerListKey = Key('studio_section_arranger_list');
  static const Key fxChainAndPunchInPanelKey = Key(
    'studio_fx_chain_and_punch_in_panel',
  );
  static const Key punchInIntensitySliderKey = Key(
    'studio_punch_in_intensity_slider',
  );
  static const Key moduleLibraryBrowserKey = Key(
    'studio_module_library_browser',
  );
  static const Key moduleSearchFieldKey = Key('studio_module_search_field');
  static const Key coProducerDrawerKey = Key('studio_coproducer_drawer');
  static const Key coProducerPromptFieldKey = Key(
    'studio_coproducer_prompt_field',
  );
  static const Key coProducerSendButtonKey = Key(
    'studio_coproducer_send_button',
  );
  static const Key coProducerApplyCodeButtonKey = Key(
    'studio_coproducer_apply_code_button',
  );
  static const Key preferencesButtonKey = Key('studio_preferences_button');
  static const Key inPlaceMixerToggleKey = Key('studio_in_place_mixer_toggle');
  static const Key trackFileTabStripKey = Key('studio_track_file_tab_strip');
  static const Key infoViewHudKey = Key('studio_info_view_hud');
  static const Key topBarMasterMeterKey = Key('top_bar_master_meter');
}
