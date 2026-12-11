/// Compact 6-track groove composition (`kick`, `snare`, `hat`, `clap`, `sub`, `lead`,
/// `#intro` 4bars + `#drop` 4bars at 128 BPM) used by focused widget/controller tests that
/// exercise specific 6-track interactions independently of the shipped multi-section starter song.
const String kCompactSixTrackGrooveScript = '''
bpm: 128
root: C3
scale: #minor

macro filter = 0.65 { lead.cutoff: 3khz..14khz }
macro space  = 0.5 { lead.chorus.mix: 0.2..0.5 }
macro drive  = 0.45 { lead.drive: 0.1..0.4 }
macro pump   = 0.6 { kick.punch: 0.4..0.7 }

kick  = Drum(#kick, punch: 0.56, gain: 0.72)
snare = Drum(#snare, snap: 0.4, gain: 0.52)
hat = Drum(
    #hat_closed,
    brightness: 8.6khz,
    decay: 80ms,
    tone: 0.7,
    spread: 0.85,
    gain: 0.7,
)
clap = Drum(#clap, gain: 0.6).reverb(mode: #plate, mix: 0.32)
sub = PolySynth(
    waveform: #sine,
    cutoff: 520hz,
    res: 0.18,
    drive: 0.2,
    gain: 0.92,
)
    .compress(sidechain: kick, ratio: 5, thresh: -18db)
lead = PolySynth(
    waveform: #supersaw,
    waveform_secondary: #pulse,
    osc_mix: 0.4,
    fm_amount: 0.34,
    unison: 0.9,
    detune: 0.13,
    cutoff: 8.8khz,
    drive: 0.22,
    gain: 0.78,
)
    .chorus(mode: #ensemble, mix: 0.44)
    .width(1.36)

#intro 4bars {
    kick [ X@0.82 _ _ _  x _ _ _  X _ _ _  x _ _ _
         | X@0.82 _ _ _  x _ _ _  X _ _ _  x _ _ _ ]
    hat  [_ _ x _  _ _ X _  _ _ x _  _ _ x*2 _]
    clap [x(3, 8)]
    sub  [ C2@0.88  ~ _ C2@0.7 _ _ G2@0.72 _ C2@0.86 ~ _ _ _ _ Eb2@0.72 _
         | Ab1@0.88 ~ _ Ab1@0.7 _ _ Eb2@0.72 _ Ab1@0.86 ~ _ _ _ _ G1@0.72 _
         | F1@0.88 ~ _ F1@0.7 _ _ C2@0.72 _ F1@0.86 ~ _ _ _ _ Ab1@0.72 _
         | G1@0.9 ~ _ G1@0.74 _ _ D2@0.76 _ G1@0.92 _ _ _ _ _ _ _ ]
    lead [C4@0.9 Eb4@0.7 G4 Bb4  G4 Eb4@0.7 C4 G3@0.6]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ x*2 x*4]
    hat   [x o X o  x o x*2 _  x o X o  x o x*2 _]
    clap  [x(3, 8)]
    sub   [C2@0.95 C2@0.7 Eb2 C2  F2@0.9 F2 G2 Bb1@0.7]
    lead  [C5@0.9 Bb4@0.7 G4 Eb4  F4@0.9 G4 Eb4 C4@0.7]
}

song {
    #intro
    #drop
}
''';
