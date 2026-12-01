part of 'browser_models.dart';

/// Studio-grade, multi-section built-in `Tona` templates, synth patches, and
/// drum kits surfaced in the Left Browser's `Presets / Templates` tab.
const List<BrowserItem> kBuiltinStudioPresetCatalog = <BrowserItem>[
  BrowserItem(
    id: 'dnb_starter',
    name: 'Drum & Bass 174 BPM',
    tab: BrowserTab.presets,
    category: 'Templates',
    description:
        'Rolling 174 BPM liquid/neuro DnB with 2-step break, wide Reese, sub & atmospheric chords',
    trackType: 'template',
    presetCode: '''
bpm: 174
root: F2
scale: #minor

kick = Drum(#kick, punch: 0.9, decay: 185ms, gain: 0.68)
snare = Drum(#snare, snap: 0.88, tone: 0.62, decay: 170ms, gain: 0.86)
    .reverb(mode: #plate, decay: 0.9s, damp: 0.4, mix: 0.28)
hat_c = Drum(#hat_closed, brightness: 9.8khz, decay: 44ms, tone: 0.64, spread: 0.96, gain: 0.66)
    .lpf(cutoff: 11.8khz)
hat_o = Drum(#hat_open, brightness: 9.6khz, decay: 150ms, tone: 0.62, spread: 0.96, gain: 0.5)
    .lpf(cutoff: 11.8khz)
sub = PolySynth(waveform: #saw, cutoff: 118hz, res: 0.12, drive: 0.16, attack: 6ms, decay: 240ms, sustain: 0.82, release: 80ms, gain: 0.5)
reese = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.44, unison: 0.92, detune: 0.18, spread: 0.96, cutoff: 2.8khz, res: 0.22, filter_env_amount: 14semitones, attack: 10ms, decay: 280ms, sustain: 0.68, release: 140ms, gain: 0.66)
    .hpf(cutoff: 290hz)
    .chorus(mode: #ensemble, rate: 0.52hz, depth: 0.54, mix: 0.48)
    .tape_effect(drive: 0.2, tone: 13khz, flutter: 0.002, mix: 0.2)
    .lpf(cutoff: 12.5khz)
    .stereo_imager(width: 1.85, freq_width: 0.7)
pad = PolySynth(waveform: #saw, waveform_secondary: #pad, osc_mix: 0.5, unison: 0.88, detune: 0.14, spread: 0.96, cutoff: 3.4khz, res: 0.14, attack: 75ms, decay: 580ms, sustain: 0.78, release: 460ms, gain: 0.64)
    .hpf(cutoff: 340hz)
    .chorus(mode: #ensemble, rate: 0.36hz, depth: 0.5, mix: 0.46)
    .ping_pong(time: 3/16, feedback: 0.34, mix: 0.34)
    .reverb(mode: #hall, decay: 2.1s, damp: 0.36, mix: 0.34)
    .stereo_imager(width: 1.9, freq_width: 0.72)

kick.duck(sub, amount: 0.62, attack: 3ms, release: 80ms)
kick.duck(reese, amount: 0.44, attack: 4ms, release: 85ms)
kick.duck(pad, amount: 0.34, attack: 6ms, release: 105ms)

mix {
    kick    -1.0db
    snare   0.6db   pan: -0.08
    hat_c   -3.8db  pan: 0.44
    hat_o   -4.8db  pan: -0.42
    sub     -1.8db
    reese   0.8db
    pad     0.4db   pan: 0.18
    master  0db
}

#intro 4bars {
    hat_c [x@0.72 o x@0.6 o  x@0.76 o x@0.64 o  x@0.72 o x@0.6 o  x@0.8 o x*2@0.66 o]
    snare [_ _ _ _  x@0.68 _ _ o  _ _ _ _  x@0.72 _ o _]
    sub   [F1@0.86:1bar  Db1@0.84:1bar  Eb1@0.82:1bar  C1@0.84:1bar]
    pad   [<F4 Ab4 C5 Eb5>@0.8:1bar  <Db4 F4 Ab4 C5>@0.78:1bar  <Eb4 G4 Bb4 D5>@0.78:1bar  <C4 Eb4 G4 Bb4>@0.78:1bar]
    pad.cutoff 2.4khz -> 4.0khz over 4bars
}

#drop 4bars {
    kick  [X _ _ _  _ _ _ _  _ _ X _  _ _ _ _]
    snare [_ _ _ _  X _ _ o  _ o _ _  X _ _ o]
    hat_c [x@0.78 o x@0.66 o  x@0.82 o x@0.68 o  x@0.78 o x@0.66 o  x@0.84 o x*2@0.72 o]
    hat_o [_ _ x@0.62 _  _ _ _ _  _ _ x@0.58 _  _ _ x@0.66 _]
    sub   [F1@0.92:1bar  Db1@0.9:1bar  Eb1@0.88:1bar  C1@0.9:1bar]
    reese [F2@0.9:2beats Ab2@0.82:2beats  Db2@0.88:2beats F2@0.82:2beats  Eb2@0.88:2beats G2@0.82:2beats  C2@0.9:2beats Bb1@0.84:2beats]
    pad   [<F4 Ab4 C5 Eb5>@0.8:1bar  <Db4 F4 Ab4 C5>@0.78:1bar  <Eb4 G4 Bb4 D5>@0.78:1bar  <C4 Eb4 G4 Bb4>@0.8:1bar]
    reese.cutoff 2.0khz -> 3.6khz over 4bars
}

song {
    #intro
    #drop
}
''',
    tags: <String>['template', 'dnb', 'drum and bass', '174bpm', 'starter'],
  ),
  BrowserItem(
    id: 'synthwave_sunset',
    name: 'Synthwave Sunset',
    tab: BrowserTab.presets,
    category: 'Templates',
    description:
        '80s retro nightdrive with gated plate snare, rolling analog bass, wide brass pad & stereo arp',
    trackType: 'template',
    presetCode: '''
bpm: 118
root: A2
scale: #minor

kick = Drum(#kick, punch: 0.88, decay: 215ms, gain: 0.7)
snare = Drum(#snare, snap: 0.82, tone: 0.56, decay: 210ms, gain: 0.88)
    .reverb(mode: #plate, decay: 1.45s, damp: 0.3, mix: 0.38)
hat = Drum(#hat_closed, brightness: 10.2khz, decay: 54ms, tone: 0.66, spread: 0.94, gain: 0.66)
    .lpf(cutoff: 11.5khz)
clap = Drum(#clap, tone: 0.52, decay: 190ms, spread: 0.96, gain: 0.78)
    .reverb(mode: #plate, decay: 1.3s, damp: 0.32, mix: 0.34)
bass = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.32, unison: 0.45, detune: 0.08, cutoff: 420hz, res: 0.2, filter_env_amount: 12semitones, attack: 6ms, decay: 185ms, sustain: 0.42, release: 90ms, gain: 0.6)
    .tape_effect(drive: 0.18, tone: 13.5khz, flutter: 0.002, mix: 0.18)
arp = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.42, unison: 0.78, detune: 0.13, spread: 0.94, cutoff: 2.8khz, res: 0.18, filter_env_amount: 14semitones, attack: 8ms, decay: 190ms, sustain: 0.32, release: 240ms, gain: 0.74)
    .hpf(cutoff: 280hz)
    .chorus(mode: #ensemble, rate: 0.45hz, depth: 0.48, mix: 0.42)
    .ping_pong(time: 3/16, feedback: 0.36, mix: 0.38)
    .reverb(mode: #plate, decay: 1.6s, damp: 0.34, mix: 0.28)
pad = PolySynth(waveform: #saw, waveform_secondary: #pad, osc_mix: 0.48, unison: 0.9, detune: 0.16, spread: 0.96, cutoff: 2.1khz, res: 0.14, attack: 100ms, decay: 580ms, sustain: 0.76, release: 420ms, gain: 0.56)
    .hpf(cutoff: 290hz)
    .chorus(mode: #ensemble, rate: 0.38hz, depth: 0.56, mix: 0.48)
    .reverb(mode: #hall, decay: 2.1s, damp: 0.34, mix: 0.32)
    .stereo_imager(width: 1.85, freq_width: 0.7)

kick.duck(bass, amount: 0.56, attack: 4ms, release: 95ms)
kick.duck(pad, amount: 0.44, attack: 6ms, release: 120ms)
kick.duck(arp, amount: 0.3, attack: 5ms, release: 100ms)

mix {
    kick    1.2db
    snare   1.7db   pan: -0.05
    clap    -0.2db  pan: -0.36
    hat     -1.6db  pan: 0.42
    bass    0.7db
    arp     1.2db   pan: 0.2
    pad     0db     pan: -0.16
    master  0db
}

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat  [o _ x@0.78 _  o _ x@0.82 _  o _ x@0.78 _  o _ x@0.86 _]
    bass [A1@0.88 A2@0.66 A1@0.82 A2@0.64  A1@0.88 A2@0.66 A1@0.82 A2@0.64  F1@0.88 F2@0.66 F1@0.82 F2@0.64  F1@0.88 F2@0.66 F1@0.82 F2@0.64]/2
    arp  [A3@0.78 C4@0.68 E4@0.8 A4@0.86  G4@0.74 E4@0.66 C4@0.72 E4@0.68  F3@0.78 A3@0.68 C4@0.8 E4@0.84  F4@0.76 E4@0.66 C4@0.72 A3@0.68]/2
    pad  [<A3 C4 E4 G4>@0.74:2bars  <F3 A3 C4 E4>@0.74:2bars]
    arp.cutoff 1.8khz -> 3.4khz over 4bars
}

#chorus 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ o]
    clap  [_ _ _ _  x@0.82 _ _ _  _ _ _ _  x@0.86 _ _ _]
    hat   [x@0.74 o x@0.86 o  x@0.74 o x@0.88 o  x@0.74 o x@0.86 o  x@0.78 o X x*2@0.74]
    bass  [A1@0.92 A2@0.7 A1@0.86 A2@0.68  A1@0.92 A2@0.7 A1@0.86 A2@0.68  F1@0.92 F2@0.7 F1@0.86 F2@0.68  F1@0.92 F2@0.7 F1@0.86 F2@0.68  C2@0.9 C3@0.68 C2@0.84 C3@0.66  C2@0.9 C3@0.68 C2@0.84 C3@0.66  G1@0.9 G2@0.68 G1@0.84 G2@0.66  G1@0.9 G2@0.68 G1@0.84 G2@0.66]/2
    arp   [A4@0.86 E4@0.7 C4@0.76 E4@0.7  G4@0.82 E4@0.68 C4@0.74 E4@0.68  F4@0.84 C4@0.68 A3@0.74 C4@0.7  E4@0.82 C4@0.68 A3@0.74 C4@0.68  G4@0.86 E4@0.7 C4@0.76 E4@0.7  B4@0.84 G4@0.7 E4@0.74 C4@0.68  B4@0.88 G4@0.72 D4@0.76 G4@0.7  F4@0.84 D4@0.7 B3@0.74 G3@0.68]/2
    pad   [<A3 C4 E4 G4>@0.8:1bar  <F3 A3 C4 E4>@0.78:1bar  <C4 E4 G4 B4>@0.78:1bar  <G3 B3 D4 F4>@0.8:1bar]
    pad.cutoff 1.6khz -> 2.9khz over 4bars
}

song {
    #intro
    #chorus
}
''',
    tags: <String>['template', 'synthwave', '80s', 'retro', 'sunset'],
  ),
  BrowserItem(
    id: 'lofi_hiphop',
    name: 'Lo-Fi Hip Hop',
    tab: BrowserTab.presets,
    category: 'Templates',
    description:
        'Warm dusty chillhop with jazz 9th electric piano chords, deep sub, and soft boom-bap pocket',
    trackType: 'template',
    presetCode: '''
bpm: 86
root: D3
scale: #dorian

kick = Drum(#kick, punch: 0.72, decay: 205ms, gain: 0.62)
snare = Drum(#snare, snap: 0.7, tone: 0.56, decay: 160ms, gain: 0.84)
    .reverb(mode: #plate, decay: 0.85s, damp: 0.44, mix: 0.28)
hat = Drum(#hat_closed, brightness: 10.6khz, decay: 52ms, tone: 0.64, spread: 0.94, gain: 0.66)
keys = TinePiano(cutoff: 3.6khz, tine_mix: 0.64, tremolo_rate: 4.2hz, drive: 0.14, gain: 0.86)
    .hpf(cutoff: 360hz)
    .chorus(mode: #ensemble, rate: 0.44hz, depth: 0.48, mix: 0.44)
    .tape_effect(drive: 0.18, tone: 15khz, flutter: 0.005, mix: 0.2)
    .reverb(mode: #plate, decay: 1.5s, damp: 0.4, mix: 0.3)
    .stereo_imager(width: 1.85, freq_width: 0.68)
sub = PolySynth(waveform: #triangle, cutoff: 145hz, res: 0.08, attack: 12ms, decay: 280ms, sustain: 0.8, release: 140ms, gain: 0.52)
lead = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.42, unison: 0.76, detune: 0.12, spread: 0.94, cutoff: 3.2khz, res: 0.16, filter_env_amount: 12semitones, attack: 14ms, decay: 300ms, sustain: 0.48, release: 300ms, gain: 0.74)
    .hpf(cutoff: 420hz)
    .chorus(mode: #ensemble, rate: 0.4hz, depth: 0.46, mix: 0.4)
    .ping_pong(time: 3/16, feedback: 0.34, mix: 0.36)
    .reverb(mode: #plate, decay: 1.6s, damp: 0.38, mix: 0.3)
    .stereo_imager(width: 1.8, freq_width: 0.68)

kick.duck(sub, amount: 0.48, attack: 5ms, release: 110ms)
kick.duck(keys, amount: 0.32, attack: 8ms, release: 130ms)

mix {
    kick    0.3db
    snare   2.0db   pan: -0.1
    hat     -1.7db  pan: 0.44
    keys    2.1db   pan: -0.22
    sub     -0.9db
    lead    2.7db   pan: 0.28
    master  0db
}

#intro 4bars {
    hat  [x@0.72 _ o _  x@0.76 _ o _  x@0.7 _ o _  x@0.78 _ o x@0.58]
    keys [<D4 F4 A4 C5 E5>@0.8:1bar  <G3 B3 D4 F4 A4>@0.78:1bar  <C4 E4 G4 B4 D5>@0.78:1bar  <A3 C4 E4 G4 B4>@0.76:1bar]
    sub  [D2@0.82:1bar  G1@0.8:1bar  C2@0.82:1bar  A1@0.78:1bar]
    lead [A4@0.74 _ G4@0.62 F4@0.72  E4@0.7 _ D4@0.62 C4@0.66]
}

#groove 4bars {
    kick  [X _ _ _  _ _ _ x@0.68  _ _ X _  _ _ o _]
    snare [_ _ _ _  X _ _ o  _ _ _ _  X _ _ o]
    hat   [x@0.76 _ o x@0.54  x@0.8 _ o _  x@0.74 _ o x@0.56  x@0.82 _ o x*2@0.62]
    keys  [<D4 F4 A4 C5 E5>@0.82:1bar  <G3 B3 D4 F4 A4>@0.8:1bar  <C4 E4 G4 B4 D5>@0.8:1bar  <A3 C4 E4 G4 B4>@0.78:1bar]
    sub   [D2@0.86:3beats D2@0.62:1beat  G1@0.84:3beats G1@0.6:1beat  C2@0.86:3beats C2@0.62:1beat  A1@0.82:2beats C2@0.68:2beats]
    lead  [D5@0.78 _ A4@0.68 G4@0.74  F4@0.78 _ E4@0.66 D4@0.72  C5@0.76 _ G4@0.66 F4@0.72  E4@0.76 _ D4@0.68 C4@0.64]
    keys.cutoff 2.8khz -> 3.9khz over 4bars
}

song {
    #intro
    #groove
}
''',
    tags: <String>['template', 'lofi', 'chill', 'electric piano', 'hiphop'],
  ),
  BrowserItem(
    id: 'techno_peak',
    name: 'Peak Time Techno',
    tab: BrowserTab.presets,
    category: 'Templates',
    description:
        '132 BPM warehouse peak-time techno with sidechained sub rumble, resonant acid & dub stabs',
    trackType: 'template',
    presetCode: '''
bpm: 132
root: C2
scale: #phrygian

kick = Drum(#kick, punch: 0.9, decay: 200ms, gain: 0.66)
clap = Drum(#clap, tone: 0.54, decay: 165ms, spread: 0.96, gain: 0.8)
    .reverb(mode: #plate, decay: 1.25s, damp: 0.38, mix: 0.3)
hat_c = Drum(#hat_closed, brightness: 9.8khz, decay: 40ms, tone: 0.64, spread: 0.96, gain: 0.6)
    .lpf(cutoff: 11.6khz)
hat_o = Drum(#hat_open, brightness: 9.6khz, decay: 160ms, tone: 0.62, spread: 0.96, gain: 0.52)
    .lpf(cutoff: 11.6khz)
ride = Drum(#ride, brightness: 9.8khz, decay: 240ms, gain: 0.44)
    .lpf(cutoff: 11.6khz)
sub = PolySynth(waveform: #saw, cutoff: 115hz, res: 0.14, drive: 0.2, attack: 5ms, decay: 190ms, sustain: 0.78, release: 85ms, gain: 0.5)
acid = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.42, unison: 0.78, detune: 0.12, spread: 0.94, cutoff: 2.2khz, res: 0.42, filter_env_amount: 16semitones, attack: 5ms, decay: 175ms, sustain: 0.38, release: 105ms, gain: 0.78)
    .hpf(cutoff: 270hz)
    .chorus(mode: #ensemble, rate: 0.46hz, depth: 0.48, mix: 0.4)
    .tape_effect(drive: 0.24, tone: 12.8khz, flutter: 0.002, mix: 0.22)
    .lpf(cutoff: 12.5khz)
    .ping_pong(time: 3/16, feedback: 0.34, mix: 0.36)
    .reverb(mode: #plate, decay: 1.3s, damp: 0.38, mix: 0.26)
    .stereo_imager(width: 1.85, freq_width: 0.7)
stab = PolySynth(waveform: #saw, unison: 0.88, detune: 0.15, spread: 0.96, cutoff: 2.8khz, res: 0.22, filter_env_amount: 13semitones, attack: 8ms, decay: 260ms, sustain: 0.32, release: 300ms, gain: 0.76)
    .hpf(cutoff: 320hz)
    .chorus(mode: #ensemble, rate: 0.48hz, depth: 0.5, mix: 0.44)
    .ping_pong(time: 3/16, feedback: 0.42, mix: 0.42)
    .reverb(mode: #hall, decay: 2.0s, damp: 0.36, mix: 0.36)
    .stereo_imager(width: 1.9, freq_width: 0.72)

kick.duck(sub, amount: 0.68, attack: 3ms, release: 95ms)
kick.duck(acid, amount: 0.42, attack: 4ms, release: 88ms)
kick.duck(stab, amount: 0.38, attack: 5ms, release: 100ms)

mix {
    kick    1.9db
    clap    2.7db   pan: -0.28
    hat_c   -1.7db  pan: 0.46
    hat_o   -1.5db  pan: -0.44
    ride    -2.9db  pan: 0.48
    sub     1.3db
    acid    4.3db   pan: 0.16
    stab    3.9db   pan: -0.26
    master  0db
}

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat_c [x@0.7 o x@0.62 o  x@0.74 o x@0.62 o  x@0.7 o x@0.62 o  x@0.76 o x@0.64 o]
    sub   [C1@0.86 C1@0.64 C1@0.78 C1@0.62  C1@0.86 C1@0.64 C1@0.78 C1@0.62]
    acid  [C3@0.84 C3@0.62 Db3@0.8 C3@0.6  G2@0.82 _ Bb2@0.76 C3@0.68]
    acid.cutoff 1.6khz -> 2.8khz over 4bars
}

#peak 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ x@0.64]
    clap  [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat_c [x@0.78 o x@0.68 o  x@0.82 o x@0.68 o  x@0.78 o x@0.68 o  x@0.86 o x*2@0.72 o]
    hat_o [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
    ride  [x@0.64 _ o _  x@0.62 _ o _  x@0.64 _ o _  x@0.66 _ o _]
    sub   [C1@0.92 C1@0.68 C1@0.84 C1@0.66  C1@0.92 C1@0.68 Db1@0.84 Bb0@0.74]
    acid  [C3@0.88 C3@0.68 Eb3@0.86 C3@0.66  G3@0.88 Db3@0.76 Bb2@0.84 C3@0.72]
    stab  [<C4 Eb4 G4 Bb4>@0.84:2beats _:2beats  _:2beats <Db4 F4 Ab4>@0.78:2beats  _:1bar  <C4 Eb4 G4>@0.8:2beats _:2beats]
    acid.cutoff 2.0khz -> 3.4khz over 4bars
}

song {
    #intro
    #peak
}
''',
    tags: <String>['template', 'techno', 'peak', 'acid', '132bpm'],
  ),
  BrowserItem(
    id: 'deep_house_golden',
    name: 'Golden Hour Deep House',
    tab: BrowserTab.presets,
    category: 'Templates',
    description:
        '122 BPM warm soulful deep house with bouncy sub, minor-9th chord stabs & silky open hats',
    trackType: 'template',
    presetCode: '''
bpm: 122
root: G2
scale: #minor

kick = Drum(#kick, punch: 0.84, decay: 205ms, gain: 0.64)
clap = Drum(#clap, tone: 0.54, decay: 165ms, spread: 0.96, gain: 0.78)
    .reverb(mode: #plate, decay: 1.15s, damp: 0.38, mix: 0.3)
hat_c = Drum(#hat_closed, brightness: 10.6khz, decay: 44ms, tone: 0.66, spread: 0.94, gain: 0.62)
hat_o = Drum(#hat_open, brightness: 10.4khz, decay: 155ms, tone: 0.64, spread: 0.96, gain: 0.54)
sub = PolySynth(waveform: #saw, cutoff: 132hz, res: 0.14, drive: 0.16, attack: 7ms, decay: 220ms, sustain: 0.68, release: 95ms, gain: 0.52)
chords = TinePiano(cutoff: 3.4khz, tine_mix: 0.62, tremolo_rate: 4.4hz, drive: 0.12, gain: 0.84)
    .hpf(cutoff: 340hz)
    .chorus(mode: #ensemble, rate: 0.44hz, depth: 0.5, mix: 0.46)
    .ping_pong(time: 3/16, feedback: 0.34, mix: 0.36)
    .reverb(mode: #plate, decay: 1.6s, damp: 0.36, mix: 0.3)
    .stereo_imager(width: 1.85, freq_width: 0.7)
pluck = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.42, unison: 0.82, detune: 0.13, spread: 0.96, cutoff: 3.1khz, res: 0.18, filter_env_amount: 14semitones, attack: 6ms, decay: 200ms, sustain: 0.3, release: 240ms, gain: 0.8)
    .hpf(cutoff: 360hz)
    .chorus(mode: #ensemble, rate: 0.42hz, depth: 0.48, mix: 0.42)
    .ping_pong(time: 3/16, feedback: 0.36, mix: 0.38)
    .reverb(mode: #plate, decay: 1.45s, damp: 0.38, mix: 0.28)
    .stereo_imager(width: 1.85, freq_width: 0.7)

kick.duck(sub, amount: 0.58, attack: 4ms, release: 95ms)
kick.duck(chords, amount: 0.4, attack: 6ms, release: 110ms)
kick.duck(pluck, amount: 0.28, attack: 5ms, release: 95ms)

mix {
    kick    1.0db
    clap    1.4db   pan: -0.24
    hat_c   -2.2db  pan: 0.46
    hat_o   -2.0db  pan: -0.44
    sub     0.4db
    chords  3.0db   pan: -0.22
    pluck   3.2db   pan: 0.26
    master  0db
}

#intro 4bars {
    kick   [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat_o  [_ _ x@0.72 _  _ _ x@0.74 _  _ _ x@0.72 _  _ _ x@0.76 _]
    sub    [G1@0.88 _ _ G1@0.7  _ _ G1@0.82 _  Bb1@0.86 _ _ Bb1@0.68  _ _ Bb1@0.8 _  Eb1@0.86 _ _ Eb1@0.68  _ _ Eb1@0.8 _  F1@0.84 _ _ F1@0.68  _ _ F1@0.8 _]/2
    chords [<G3 Bb3 D4 F4 A4>@0.8:1bar  <Bb3 D4 F4 A4>@0.76:1bar  <Eb3 G3 Bb3 D4 F4>@0.78:1bar  <F3 A3 C4 Eb4>@0.76:1bar]
    pluck  [D4@0.74 _ F4@0.66 G4@0.78  Bb4@0.82 G4@0.62 F4@0.68 D4@0.62]
}

#groove 4bars {
    kick   [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    clap   [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat_c  [o x@0.64 _ o  o x@0.68 _ o  o x@0.64 _ o  o x@0.72 _ x*2@0.64]
    hat_o  [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
    sub    [G1@0.9 _ _ G1@0.72  _ G1@0.66 G1@0.84 _  Bb1@0.88 _ _ Bb1@0.7  _ Bb1@0.66 Bb1@0.82 _  Eb1@0.88 _ _ Eb1@0.7  _ Eb1@0.64 Eb1@0.82 _  F1@0.86 _ _ F1@0.7  _ F1@0.66 D2@0.74 _]/2
    chords [<G3 Bb3 D4 F4 A4>@0.84:1bar  <Bb3 D4 F4 A4>@0.78:1bar  <Eb3 G3 Bb3 D4 F4>@0.82:1bar  <F3 A3 C4 Eb4>@0.8:1bar]
    pluck  [D4@0.8 _ F4@0.72 G4@0.84  Bb4@0.88 G4@0.68 F4@0.76 D4@0.68]
    chords.cutoff 2.8khz -> 4.0khz over 4bars
}

song {
    #intro
    #groove
}
''',
    tags: <String>['template', 'house', 'deep house', '122bpm', 'soulful'],
  ),
  BrowserItem(
    id: 'ambient_lydian_glass',
    name: 'Lydian Glass Ambient',
    tab: BrowserTab.presets,
    category: 'Templates',
    description:
        '78 BPM cinematic Lydian shimmer pad, glass bell motif with dotted echo & warm bass pedal',
    trackType: 'template',
    presetCode: '''
bpm: 78
root: F3
scale: #lydian

pedal = PolySynth(waveform: #saw, cutoff: 145hz, res: 0.08, attack: 160ms, decay: 600ms, sustain: 0.84, release: 520ms, gain: 0.54)
pad = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.44, unison: 0.56, detune: 0.08, spread: 0.28, cutoff: 6.8khz, res: 0.14, attack: 200ms, decay: 800ms, sustain: 0.82, release: 680ms, gain: 0.52)
    .hpf(cutoff: 320hz)
    .chorus(mode: #ensemble, rate: 0.26hz, depth: 0.24, mix: 0.22)
    .reverb(mode: #hall, decay: 2.6s, damp: 0.16, mix: 0.28)
bells = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.36, unison: 0.48, detune: 0.08, spread: 0.34, cutoff: 8.8khz, res: 0.16, filter_env_amount: 14semitones, attack: 8ms, decay: 260ms, sustain: 0.28, release: 360ms, gain: 0.72)
    .hpf(cutoff: 420hz)
    .ping_pong(time: 3/16, feedback: 0.36, mix: 0.24)
    .reverb(mode: #hall, decay: 2.4s, damp: 0.14, mix: 0.26)
shimmer = Drum(#hat_closed, brightness: 13.4khz, decay: 68ms, tone: 0.76, spread: 0.65, gain: 0.62)
    .reverb(mode: #hall, decay: 2.0s, damp: 0.18, mix: 0.32)

mix {
    pedal   -3.4db
    pad     -2.2db
    bells   -0.8db  pan: 0.12
    shimmer -5.0db  pan: -0.2
    master  0db
}

#drift 4bars {
    pedal   [F1@0.8:2bars  G1@0.78:2bars]
    pad     [<F4 A4 C5 E5>@0.78:2bars  <G4 B4 D5 E5>@0.76:2bars]
    bells   [C5@0.78 _ E5@0.7 _  B4@0.76 _ A4@0.68 G4@0.72]
    shimmer [o _ x@0.52 _  o _ x@0.54 _]
    pad.cutoff 4.8khz -> 7.6khz over 4bars
}

#bloom 4bars {
    pedal   [F1@0.82:1bar  D1@0.78:1bar  E1@0.76:1bar  G1@0.8:1bar]
    pad     [<F4 A4 C5 E5 B5>@0.8:1bar  <D4 F4 A4 C5 E5>@0.78:1bar  <E4 G4 B4 D5>@0.76:1bar  <G4 B4 D5 F5>@0.78:1bar]
    bells   [E5@0.8 _ B4@0.7 C5@0.76  A4@0.72 _ G4@0.66 F4@0.7]
    shimmer [o _ x@0.56 _  o _ x@0.58 _]
    pad.cutoff 7.6khz -> 5.0khz over 4bars
}

song {
    #drift
    #bloom
}
''',
    tags: <String>['template', 'ambient', 'lydian', 'pad', 'cinematic'],
  ),
  BrowserItem(
    id: 'preset_reese_sub',
    name: 'Reese Sub Bass Patch',
    tab: BrowserTab.presets,
    category: 'Synth Presets',
    description:
        'Detuned stereo Reese layered over a tight mono sub fundamental with rhythmic pulse',
    trackType: 'synth',
    presetCode: '''
bpm: 174
root: F2
scale: #minor

sub = PolySynth(waveform: #saw, cutoff: 118hz, res: 0.1, drive: 0.16, attack: 6ms, decay: 240ms, sustain: 0.84, release: 90ms, gain: 0.5)
reese = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.46, unison: 0.9, detune: 0.2, spread: 0.92, cutoff: 6.2khz, res: 0.24, filter_env_amount: 14semitones, attack: 10ms, decay: 300ms, sustain: 0.74, release: 150ms, gain: 0.76)
    .hpf(cutoff: 260hz)
    .tape_effect(drive: 0.24, tone: 14.8khz, flutter: 0.002, mix: 0.24)
    .chorus(mode: #ensemble, rate: 0.54hz, depth: 0.5, mix: 0.44)
    .stereo_imager(width: 1.65, freq_width: 0.62)
hat = Drum(#hat_closed, brightness: 12.8khz, decay: 46ms, tone: 0.72, spread: 0.92, gain: 0.8)
    .lpf(cutoff: 17.2khz)

mix {
    sub     -1.2db
    reese   1.8db
    hat     -1.2db  pan: 0.36
    master  0db
}

#intro 4bars {
    sub   [F1@0.9:1bar  Ab1@0.86:1bar  Eb1@0.84:1bar  G1@0.88:1bar]
    reese [F2@0.92:2beats F2@0.8:2beats  Ab2@0.9:1bar  Eb2@0.88:1bar  G2@0.92:1bar]
    hat   [x@0.78 o x@0.66 o  x@0.8 o x@0.68 o]
    reese.cutoff 4.8khz -> 7.4khz over 4bars
}

song {
    #intro
}
''',
    tags: <String>['synth', 'preset', 'reese', 'bass', 'sub'],
  ),
  BrowserItem(
    id: 'preset_velvet_tine',
    name: 'Velvet Tine Keys Patch',
    tab: BrowserTab.presets,
    category: 'Synth Presets',
    description:
        'Lush neo-soul electric piano voicings with ensemble chorus, plate shimmer & warm sub anchor',
    trackType: 'synth',
    presetCode: '''
bpm: 96
root: C3
scale: #major

keys = TinePiano(cutoff: 5.2khz, tine_mix: 0.72, tremolo_rate: 4.4hz, drive: 0.1, gain: 0.88)
    .hpf(cutoff: 380hz)
    .chorus(mode: #ensemble, rate: 0.42hz, depth: 0.44, mix: 0.4)
    .reverb(mode: #plate, decay: 1.85s, damp: 0.3, mix: 0.34)
    .stereo_imager(width: 1.6, freq_width: 0.62)
sparkle = PolySynth(waveform: #saw, waveform_secondary: #pulse, osc_mix: 0.42, unison: 0.62, detune: 0.1, spread: 0.82, cutoff: 7.4khz, res: 0.14, attack: 12ms, decay: 320ms, sustain: 0.46, release: 300ms, gain: 0.68)
    .hpf(cutoff: 440hz)
    .ping_pong(time: 3/16, feedback: 0.34, mix: 0.34)
    .reverb(mode: #plate, decay: 1.7s, damp: 0.22, mix: 0.32)
sub = PolySynth(waveform: #triangle, cutoff: 145hz, res: 0.08, attack: 16ms, decay: 320ms, sustain: 0.78, release: 180ms, gain: 0.46)
hat = Drum(#hat_closed, brightness: 12.6khz, decay: 48ms, tone: 0.72, spread: 0.9, gain: 0.76)
    .lpf(cutoff: 15.8khz)

mix {
    keys    3.0db   pan: -0.14
    sparkle 3.0db   pan: 0.24
    sub     -0.6db
    hat     0.4db   pan: 0.38
    master  0db
}

#intro 4bars {
    keys    [<C4 E4 G4 B4 D5>@0.82:1bar  <A3 C4 E4 G4 B4>@0.8:1bar  <F3 A3 C4 E4 G4>@0.8:1bar  <G3 B3 D4 F4 A4>@0.82:1bar]
    sparkle [E5@0.74 _ D5@0.64 C5@0.7  B4@0.72 _ A4@0.64 G4@0.68]
    sub     [C2@0.8:1bar  A1@0.78:1bar  F1@0.78:1bar  G1@0.8:1bar]
    hat     [o _ x@0.66 _  o _ x@0.7 _  o _ x@0.66 _  o _ x@0.72 o]
    keys.cutoff 4.2khz -> 5.8khz over 4bars
}

song {
    #intro
}
''',
    tags: <String>['synth', 'preset', 'tine', 'keys', 'velvet'],
  ),
  BrowserItem(
    id: 'preset_punch_techno_kit',
    name: 'Punch Warehouse Kit',
    tab: BrowserTab.presets,
    category: 'Drum Kits',
    description:
        'Full 5-voice punchy warehouse kit with 4x4 kick, plate clap, crisp hats & Euclidean perc',
    trackType: 'drums',
    presetCode: '''
bpm: 132
root: C2
scale: #minor

kick = Drum(#kick, punch: 0.88, decay: 200ms, gain: 0.66)
snare = Drum(#snare, snap: 0.82, tone: 0.56, decay: 165ms, gain: 0.84)
    .reverb(mode: #plate, decay: 1.05s, damp: 0.42, mix: 0.3)
clap = Drum(#clap, tone: 0.52, decay: 170ms, spread: 0.96, gain: 0.88)
    .reverb(mode: #plate, decay: 1.25s, damp: 0.4, mix: 0.36)
    .stereo_imager(width: 1.8, freq_width: 0.68)
hat_c = Drum(#hat_closed, brightness: 10.2khz, decay: 44ms, tone: 0.64, spread: 0.96, gain: 0.56)
hat_o = Drum(#hat_open, brightness: 10khz, decay: 160ms, tone: 0.62, spread: 0.96, gain: 0.5)
perc = Drum(#perc, punch: 0.72, decay: 95ms, gain: 0.88)
    .ping_pong(time: 3/16, feedback: 0.34, mix: 0.36)
    .reverb(mode: #plate, decay: 1.0s, damp: 0.4, mix: 0.28)
    .stereo_imager(width: 1.8, freq_width: 0.68)

mix {
    kick    -0.4db
    snare   1.2db   pan: -0.06
    clap    1.5db   pan: 0.24
    hat_c   -4.6db  pan: -0.28
    hat_o   -4.4db  pan: 0.3
    perc    1.6db   pan: -0.22
    master  0db
}

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ x@0.66]
    snare [_ _ _ _  x@0.76 _ _ o  _ _ _ _  x@0.8 _ _ _]
    clap  [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat_c [x@0.76 o x@0.64 o  x@0.8 o x@0.64 o  x@0.76 o x@0.64 o  x@0.84 o x*2@0.7 o]
    hat_o [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
    perc  [x(5, 16)]
}

song {
    #intro
}
''',
    tags: <String>['drums', 'kit', 'punch', 'techno', 'warehouse'],
  ),
  BrowserItem(
    id: 'preset_sub_boom_kit',
    name: 'Sub Boom Kit',
    tab: BrowserTab.presets,
    category: 'Drum Kits',
    description:
        'Deep analog boom-bap drum kit with tuned sub kick, warm snare, ghost hits & swung hats',
    trackType: 'drums',
    presetCode: '''
bpm: 92
root: D2
scale: #minor

kick = Drum(#kick, punch: 0.86, decay: 190ms, gain: 0.6)
snare = Drum(#snare, snap: 0.86, tone: 0.64, decay: 175ms, gain: 0.94)
    .reverb(mode: #plate, decay: 0.95s, damp: 0.38, mix: 0.32)
    .stereo_imager(width: 1.65, freq_width: 0.64)
clap = Drum(#clap, tone: 0.56, decay: 180ms, spread: 0.96, gain: 0.9)
    .hpf(cutoff: 380hz)
    .reverb(mode: #plate, decay: 1.1s, damp: 0.38, mix: 0.34)
    .stereo_imager(width: 1.8, freq_width: 0.68)
hat_c = Drum(#hat_closed, brightness: 10.2khz, decay: 52ms, tone: 0.64, spread: 0.94, gain: 0.58)
hat_o = Drum(#hat_open, brightness: 10khz, decay: 150ms, tone: 0.64, spread: 0.96, gain: 0.5)
perc = Drum(#perc, punch: 0.72, decay: 90ms, gain: 0.84)
    .hpf(cutoff: 360hz)
    .ping_pong(time: 3/16, feedback: 0.32, mix: 0.34)

mix {
    kick    -2.2db
    snare   1.8db   pan: -0.06
    clap    1.4db   pan: 0.22
    hat_c   -4.6db  pan: -0.26
    hat_o   -4.8db  pan: 0.28
    perc    1.0db   pan: -0.2
    master  0db
}

#intro 4bars {
    kick  [X _ _ _  _ _ _ x@0.74  _ _ X _  _ _ o _]
    snare [_ _ _ _  X _ _ o  _ o _ _  X _ _ o]
    clap  [_ _ _ _  x@0.82 _ _ _  _ _ _ _  x@0.86 _ _ _]
    hat_c [x@0.78 o x@0.66 o  x@0.82 o x@0.66 o  x@0.78 o x@0.66 o  x@0.84 o x*2@0.72 o]
    hat_o [_ _ x@0.6 _  _ _ _ _  _ _ x@0.6 _  _ _ x@0.72 _]
    perc  [x(3, 8)]
}

song {
    #intro
}
''',
    tags: <String>['drums', 'kit', 'analog', 'sub', 'boom'],
  ),
];
