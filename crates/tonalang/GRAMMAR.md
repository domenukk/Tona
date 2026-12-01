# Tona Formal Grammar & Language Reference

This document defines the normative Extended Backus-Naur Form (EBNF) grammar for **Tona** (synchronized with `SPEC.md` §§1–20) and provides executable reference examples for every grammatical construct. Every code block in this document is verified by the `grammar_spec_conformance_test` test suite.

---

## 1. Formal EBNF Specification

```ebnf
Program            ::= { Statement [ NEWLINE ] } ;

Statement          ::= GlobalDirective
                     | UseStmt
                     | Declaration
                     | PresetDecl
                     | MacroDef
                     | FunctionDef
                     | HarmonyStmt
                     | ContentStmt
                     | MixBlock
                     | SectionBlock
                     | SongBlock
                     | LiveBlock
                     | RelativeSubBlock
                     | EveryStmt
                     | RampStmt
                     | PipeStmt
                     | AssignmentStmt
                     | ExpressionStmt ;

UseStmt            ::= "use" StringLiteral ;

(* harmony is a timeline, never a track: SPEC §7 *)
HarmonyStmt        ::= "harmony" ( Pattern | Ident ) ;

(* what a track plays; LyricLine is valid only after a Voice pattern: SPEC §5, §14.4 *)
ContentStmt        ::= TrackTarget
                       ( Pattern [ MethodChain ]
                       | "(" Expression ")" [ MethodChain ]
                       | StringLiteral
                       | SectionTag
                       | Ident )
                       [ LyricLine ] ;
TrackTarget        ::= Ident [ "." Ident ] ;
LyricLine          ::= StringLiteral ;

GlobalDirective    ::= ( "bpm" | "meter" | "root" | "scale"
                       | "swing" | "groove" | "tuning" | "seed"
                       | "kit" | "automix" | "mastering" )
                       ":" Expression ;

Declaration        ::= Ident "=" Expression ;

PresetDecl         ::= "preset" Ident [ "(" [ ParamList ] ")" ] "=" ( MethodChain | Expression ) ;

MacroDef           ::= "macro" Ident "=" Expression
                       "{" { ParamPath ":" Expression ".." Expression [ "," ] } "}" ;

FunctionDef        ::= "fn" Ident "(" [ ParamList ] ")" Block ;
ParamList          ::= Ident { "," Ident } [ "," ] ;

(* shader and function bodies permit local `let x = e` and a trailing `return e`: SPEC §15.1 *)
Block              ::= "{" { BlockStmt [ NEWLINE ] } "}" ;
BlockStmt          ::= "let" Ident "=" Expression
                     | "return" Expression
                     | Statement ;

SectionBlock       ::= SectionTag [ Duration ] [ "," NamedArgList ] [ "<" SectionTag ] Block ;

RelativeSubBlock   ::= ( "at" | "last" ) "(" CallArgs ")" Block ;

EveryStmt          ::= "every" "(" CallArgs ")" Block ;

SongBlock          ::= "song" "{" { SongRow NEWLINE } "}" ;
SongRow            ::= SectionRow | TrackRow | LaneRow | MarkerRow | LoopRow ;
SectionRow         ::= [ Position ] SectionTag [ "x" Int ] { ClipProp } ;
TrackRow           ::= Ident Position ClipContent { ClipProp } ;
ClipContent        ::= SectionTag | Ident | StringLiteral | "_" ;
LaneRow            ::= ParamPath LanePoint { LanePoint } ;
LanePoint          ::= Position ":" Expression [ CurveTag ] ;
MarkerRow          ::= "marker" Position StringLiteral ;
LoopRow            ::= "loop" Position ".." Position [ "off" ] ;
Position           ::= Int [ "." Int | "+" Duration ] ;
ClipProp           ::= ( "fade_in" | "fade_out" ) ":" Duration [ CurveTag ]
                     | Ident ":" Expression
                     | "mute"
                     | "reverse" ;

MixBlock           ::= "mix" "{" { Ident [ Expression ] { MixProp } NEWLINE } "}" ;
MixProp            ::= Ident ":" Expression | "mute" ;

LiveBlock          ::= "live" "{" { LiveRow NEWLINE } "}" ;
LiveRow            ::= "launch" ":" Duration | SectionTag [ "x" Int ] "then" FollowTarget ;
FollowTarget       ::= SectionTag | "next" | "stop" | "back" ;

(* console / pad commands — never written in `.tona` source files: SPEC §16.2 *)
LiveCommand        ::= "play" [ Ident ] SectionTag [ "morph" ":" Duration ] [ "now" ]
                     | "stop" [ Ident ]
                     | "go" ( Position | SectionTag | StringLiteral ) [ "now" ]
                     | "loop" ( SectionTag | Position ".." Position | "off" )
                     | "back"
                     | "record" [ "off" ]
                     | RampStmt
                     | AssignmentStmt ;

RampStmt           ::= ParamPath [ Expression ] Segment { Segment } ;
Segment            ::= "->" Expression [ "over" Duration [ CurveTag ] ] ;

(* canonical "->"; ">" accepted on named-node routing statements: SPEC §1, §10, §11 *)
PipeStmt           ::= Expression ( "->" | ">" ) Expression { ( "->" | ">" ) Expression } ;

AssignmentStmt     ::= ( Ident | MemberAccess ) "=" Expression ;
MemberAccess       ::= Ident "." Ident [ "#" Int ] { "." Ident [ "#" Int ] } ;
ParamPath          ::= Ident { "." Ident [ "#" Int ] } ;
MethodChain        ::= "." Ident [ "(" [ CallArgs ] ")" ] { "." Ident [ "(" [ CallArgs ] ")" ] } ;

ExpressionStmt     ::= Expression ;

Expression         ::= LambdaExpr | SweepExpr ;
LambdaExpr         ::= ( Ident | "(" [ ParamList ] ")" ) "=>" ( Block | Expression ) ;
SweepExpr          ::= LayerExpr [ "->" LayerExpr [ SweepTail ] ] ;
SweepTail          ::= "over" OrExpr [ CurveTag ] ;

LayerExpr          ::= OrExpr { "|" OrExpr } ;
OrExpr             ::= AndExpr { "||" AndExpr } ;
AndExpr            ::= RelationalExpr { "&&" RelationalExpr } ;
RelationalExpr     ::= AdditiveExpr { ( ">=" | "<=" | "==" | "!=" | ">" | "<" ) AdditiveExpr } ;
AdditiveExpr       ::= MultiplicativeExpr { ( "+" | "-" ) MultiplicativeExpr } ;
MultiplicativeExpr ::= UnaryExpr { ( "*" | "/" | "%" ) UnaryExpr } ;
UnaryExpr          ::= ( "+" | "-" | "!" ) UnaryExpr
                     | PostfixExpr ;

PostfixExpr        ::= PrimaryExpr { "." Ident [ "#" Int ] [ "(" [ CallArgs ] ")" ]
                                   | "(" [ CallArgs ] ")"
                                   | "[" Expression ".." Expression "]"
                                   | Pattern
                                   | ConfigBlock } ;

PrimaryExpr        ::= NumberLiteral
                     | StringLiteral
                     | ChordLiteral
                     | NoteLiteral
                     | RomanNumeral
                     | SymbolTag
                     | Pattern
                     | ConfigBlock
                     | "(" Expression ")"
                     | "Bus" "(" [ CallArgs ] ")"
                     | "Layer" "(" [ CallArgs ] ")"
                     | Ident ;

(* pattern: bars separated by "|" (SPEC §5.3), optional grid division and repeat count *)
Pattern            ::= "[" Bar { "|" Bar } "]" [ "/" Int [ "t" ] ] [ "*" Int ] ;
Bar                ::= { StepItem } ;
SubdivisionGroup   ::= "[" StepSeq { "," StepSeq } "]" ;
StepSeq            ::= StepItem { StepItem } ;

StepItem           ::= ( ChordLiteral
                       | NoteLiteral
                       | RomanNumeral
                       | ScaleDegree
                       | RelativeWalk
                       | ChordCluster
                       | GlyphRun
                       | "_"
                       | "~"
                       | SubdivisionGroup
                       | Expression )
                       { StepModifier } ;

ChordCluster       ::= "<" StepItem { StepItem } ">" ;
GlyphRun           ::= ( "X" | "x" | "o" | "_" | "~" )+ [ "(" Int "," Int [ "," Int ] ")" ] ;

StepModifier       ::= ":" Expression
                     | "@" NumberLiteral
                     | "?" [ NumberLiteral | Ident ]
                     | "*" Int
                     | "^" Int
                     | "->" NoteLiteral
                     | "(" [ CallArgs ] ")"
                     | ".rev" ;

ConfigBlock        ::= "{" [ NamedArgList ] "}" ;
CallArgs           ::= ArgAndNamedList ;   (* positional binding: SPEC §8.2 *)
ArgAndNamedList    ::= PositionalArgList [ "," NamedArgList ] [ "," ]
                     | NamedArgList [ "," ] ;
PositionalArgList  ::= Expression { "," Expression } ;
NamedArgList       ::= NamedArg { [ "," ] NamedArg } ;
NamedArg           ::= ( Ident | NoteLiteral ) ":" Expression ;

Duration           ::= NumberLiteral | Int "/" Int [ "t" ] | AdditiveExpr ;
CurveTag           ::= "#smooth" | "#lin" | "#exp" | "#step" | "#log" | "#sine" | "#equal_power" ;
SectionTag         ::= SymbolTag ;
SymbolTag          ::= "#" Ident ;

NumberLiteral      ::= Int [ "." Int ] [ Unit ] ;
Unit               ::= "hz" | "khz" | "ms" | "s" | "db"
                     | "bars" | "bar" | "beats" | "beat"
                     | "semitones" | "semitone" | "st" | "cents" | "cent"
                     | "octaves" | "octave" ;

NoteLiteral        ::= PitchClass [ "-" ] Digit ;
ChordLiteral       ::= PitchClass [ [ "-" ] Digit ] [ ChordQuality ] [ "/" PitchClass ] ;
PitchClass         ::= ( "A" | "B" | "C" | "D" | "E" | "F" | "G" ) [ "#" | "b" ] ;
ChordQuality       ::= ( "maj" | "min" | "m" | "dim" | "aug" | "sus" | "add" | "alt" | "°" | "ø" | Digit )
                       { Letter | Digit | "#" | "b" } ;
RomanNumeral       ::= [ "b" | "#" ] RomanRoot [ ChordQuality ] [ "/" PitchClass ] ;
RomanRoot          ::= "VII" | "VI" | "IV" | "V" | "III" | "II" | "I"
                     | "vii" | "vi" | "iv" | "v" | "iii" | "ii" | "i" ;
ScaleDegree        ::= [ "b" | "#" ] Int ;
RelativeWalk       ::= ( "+" | "-" ) Int ;

StringLiteral      ::= TripleString | DoubleString ;
TripleString       ::= "\"\"\"" { StringChar | NEWLINE } "\"\"\"" ;
DoubleString       ::= "\"" { EscapeSeq | StringChar } "\"" ;
EscapeSeq          ::= "\\" ( "\"" | "\\" | "n" | "r" | "t" ) ;
StringChar         ::= (* any UTF-8 scalar value other than unescaped quote or newline *) ;

Ident              ::= ( Letter | "_" ) { Letter | Digit | "_" } ;
Int                ::= Digit { Digit } ;
Letter             ::= "A".."Z" | "a".."z" ;
Digit              ::= "0".."9" ;
NEWLINE            ::= [ "\r" ] "\n" ;
```

---

## 2. Core Declarations, Buses, Layers & Signal Routing

### 2.1 Global Directives & Musical Context

Global directives configure the master transport clock, meter, harmonic key, micro-timing groove, and auto-mastering pipeline.

```tona
bpm: 126
meter: 4/4
root: F2
scale: #dorian
swing: 0.14
groove: #swing62
mastering: #club

kick = Drum(#kick, decay: 220ms).tape(0.28)

kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
```

### 2.2 Zero-Keyword Voices, `Bus(...)` Mixing & `Layer(...)` Stacking

Generators, FX busses, and multi-timbral instrument layers share a single constructor grammar:

- **Voices (`Name(args)`)** synthesize or sample audio and respond to `[steps]`.
- **`Bus(source1, source2, ...)`** sums existing audio sources into a shared processing chain (`Compressor`, `TapeEffect`, `Eq`, `Reverb`).
- **`Layer( Osc1(...), Osc2(...) )`** stacks multiple generators into a single playable composite instrument that fans out `[steps]` to all child voices.

```tona
bpm: 128
root: F2
scale: #dorian

kick  = Drum(#kick, punch: 0.9).tape(0.25)
snare = Drum(#snare).reverb(0.18)
hats  = Drum(#hat_closed, decay: 45ms)

// Bus: sums existing tracks into a shared glue-compression & tape chain
drums = Bus(kick, snare, hats).compress(ratio: 4, thresh: -16db).tape(0.2)

// Layer: combines multiple synths into one playable composite instrument
reese = Layer(Saw(voices: 6, detune: 18cents, cutoff: 680hz), Sine(octave: -1, gain: -3db))
    .tape(0.22)

kick  [X _ _ _  _ _ x _  X _ _ _  _ _ o _]
snare [_ _ _ _  X _ _ o  _ _ _ _  X _ _ _]
hats  [x o x o  x o x o  x o x o  x o x o]
reese [F1 ~ ~ _  F1 ~ _ _  C2 ~ ~ ~  Eb2 ~ ~ ~]
```

### 2.3 External Plugin Hosting (`Clap`, `Vst3`)

External CLAP and VST3 plugins are first-class tracks with parameter reflection and modulation routing.

```tona
bpm: 124
root: D3
scale: #minor

synth_plug = Clap("TonaRack.clap")
lead_plug  = Vst3("TonaRack.vst3")

lfo = Lfo(rate: 0.5hz, shape: #sine)

lfo * 0.4 -> synth_plug.cutoff

synth_plug [D3 F3 A3 C4  _ _ _ _  D3 F3 A3 C4  _ _ _ _]
lead_plug  [D2 _ D2 A2  _ _ _ _  D2 _ D2 A2  _ _ _ _]
```

### 2.4 Reusable Presets, Macros & Multi-Stage Inline FX Addressing

Inline FX chains can be addressed by stage name (`keys.lpf.res`, `drums.compress.thresh`) or 1-based stage index (`voice.eq#1.low`, `voice.eq#2.high`) when multiple stages of the same module type appear in a chain.

```tona
bpm: 125
root: C3
scale: #minor

preset telephone = .hpf(400hz).lpf(3.2khz).saturate(0.35)
fill_hat = [x x x x  o x x x  x x x x  o x x x]
macro energy = 0.5 { keys.lpf.cutoff: 600hz..4khz, lead.cutoff: 800hz..6khz }

keys = Saw(voices: 6)
    .eq(low: -3db)
    .eq(high: 2db)
    .lpf(1.6khz, res: 0.3, type: #ladder)
    .reverb(0.35)
lead = Saw(cutoff: 1.8khz).telephone()
hats = Drum(#hat_closed)

#main 4bars {
    // Address individual EQ and filter stages directly inside a section
    keys.eq#1.low = -4db
    keys.eq#2.high = 3db
    keys.lpf.res = 0.55
    energy = 0.65

    hats fill_hat
    keys   [Cm9:1bar  Fm9:1bar  Abmaj7:1bar  G7:1bar]
    lead   [C4 _ Eb4 G4  Bb4 _ G4 _  C4 _ Eb4 G4  Bb4 _ G4 _]
}
```

### 2.5 Audio-Reactive GPU Video & External Hardware/Network Signal Sinks

`VideoOut`, `OscOut`, `DmxOut`, `MidiOut`, and `CvOut` are first-class non-audio sinks. WGSL shaders read track features directly by track name (`kick.env`, `bass.rms`), and parameters accept `->` modulation cables. Under headless audio rendering (`tona-render` without `--video` or `--enable-external-io`), backward reachability pruning (`RenderSubsystemMask`) disables these sinks and their dedicated upstream modulators at zero CPU cost.

```tona
bpm: 128
root: F2
scale: #minor

fn pulse_rings(p, t) {
    let d = sd_ring(p, 0.3 + kick.env * 0.2, 0.015 + snare.flux * 0.02)
    glow(d, 0.02, 1.5) * palette(length(p) - t * 0.1 + bass.rms * 0.2)
}

kick  = Drum(#kick, punch: 0.9)
snare = Drum(#snare)
bass  = Saw(cutoff: 420hz, res: 0.45)

scene = VideoOut(
    fps: 60,
    width: 1280,
    height: 720,
    theme: #cyberpunk,
    shader: pulse_rings,
    bloom: 0.55,
)
osc = OscOut(target: "127.0.0.1:9000", path: "/vibe/kick", rate_hz: 60)
dmx = DmxOut(target: "127.0.0.1:6454", universe: 1, start_channel: 1)

kick.env(release: 80ms) * 0.4 -> scene.bloom
kick -> osc
kick -> dmx

kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
bass  [F1 _ F1 C2  Eb2 _ C2 _  F1 _ F1 C2  Eb2 _ C2 _]
```

---

## 3. Universal Pattern Notation (`track [steps]`) & Musical Theory

### 3.1 The Six Musical Vocabularies in One Bracket Grammar

Every playable track accepts `track [steps]` with space-separated visual grid alignment:

1. **Drum Glyphs**: `X` (accent `1.0`), `x` (normal `0.8`), `o` (ghost `0.35`), `_` (rest), `~` (tie), `x(k, n)` (inline Euclidean).
2. **Pitched Notes & Glides**: `F#1`, `Eb4:2`, `F#2->A2` (portamento slide), `C4*4` (ratchet).
3. **Scale Degrees**: `1`, `b3`, `4`, `5`, `b7` resolved against active `root` and `scale`.
4. **Named Chords & Inversions**: `Fm9`, `Cm9^1`, `Cmaj7/E`.
5. **Roman Numerals**: `i`, `iv7`, `V7`, `bVI`, `ii°`.
6. **Sampler Slices**: integer indices `0..15` with per-step modifiers (`6.rev`, `3(pitch: -2semitones)`).

```tona
bpm: 126
root: C3
scale: #minor

kick = Drum(#kick)
perc = Drum(#perc)
bass = Saw(cutoff: 620hz, res: 0.78, env_mod: 24semitones)
deg  = Saw(cutoff: 1.2khz)
pad  = PolySynth(waveform: #pad, cutoff: 2.2khz)
rom  = PolySynth(waveform: #tine)
brk  = Sample("breaks/think.wav").slice(8)

kick [x(3, 8)  x(3, 8)]
perc [[x x, o o o] _ x _  _ _ x _  _ _ x _]
bass [C2@1 C2@0.35 Eb2->G2 _  C2(cutoff: 2.4khz) _ Bb1 C2  _ _ _ _  _ _ _ _]
deg  [1 _ 1 b3  4 _:2 5  b7 _ _ _  _ _ _ _]
pad  [Cm9^1:1bar  Fm9:1bar  Abmaj7/C:1bar  G7:1bar].voice_lead()
rom  [i:1bar  iv7:1bar  bVI:1bar  V7:1bar]
brk  [0 1 2 3.rev  4 5 6*2 7  0 1 2 3(pitch: -2semitones)  4 5 6 7]
```

### 3.2 Track Velocity, Dynamics & Micro-Timing Nuance

Patterns and tracks compose with `.vel(...)`, `.dynamics(...)`, `.accent(...)`, `.gate(...)`, `.humanize(...)`, and `.nudge(±ms)`.

```tona
bpm: 124
root: A2
scale: #minor

snare = Drum(#snare)
hats  = Drum(#hat_closed)
lead  = Saw(cutoff: 1.5khz)

snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _].nudge(12ms)
hats  [x o x o  x o x o  x o x o  x o x o].accent(every: 4, boost: 1.25).humanize(8ms)
lead  [A3 C4 E4 G4  A4 G4 E4 C4  A3 C4 E4 G4  A4 G4 E4 C4].vel(0.3 -> 0.95).dynamics(0.35, 0.95)
```

---

## 4. Sections, `song { }`, `mix { }` & `live { }` Blocks

### 4.1 Tag-First Sections, `< #base` Inheritance, Sub-Blocks & Declarative Timeline

Sections are declared tag-first (`#name duration { ... }`), inherit via `< #base`, support `at(...)`, `last(...)`, and `every(...)` sub-blocks, and are arranged, mixed, and launched through `song { }`, `mix { }`, and `live { }`.

```tona
bpm: 128
root: F2
scale: #dorian

kick  = Drum(#kick).tape(0.28)
snare = Drum(#snare).reverb(0.2)
hats  = Drum(#hat_closed)
bass  = Saw(cutoff: 420hz, res: 0.55).tape(0.25)
keys  = Saw(voices: 6).lpf(1.4khz, res: 0.3, type: #ladder).reverb(0.4)
space = Bus().reverb(room: 0.85)
wob   = Lfo(rate: 0.5hz, shape: #sine)

wob * 600hz -> keys.cutoff

mix {
    kick    -1.5db
    snare   -3db    space: -10db
    hats    -7db    pan: 0.15
    bass    -4db
    keys    -6db    space: -8db
    space   -6db
}

#intro 4bars {
    keys [Fm9:1bar  Bb7:1bar  Eb6:1bar  Abmaj7:1bar]
    keys.cutoff 400hz -> 1.8khz over 4bars
    last(1bar) {
        snare.roll(16, dur: 1bar).vel(0.3 -> 1)
    }
}

#drop 8bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ o  _ _ _ _  X _ _ _]
    hats  [x o x o  x o x o  x o x o  x o x o]
    bass  [F1 _ F1 C2  Eb2 _ C2 _  F1 _ F1 C2  Eb2 _ C2 _]
    keys  [Fm9:2bars  Bb7:2bars  Eb6:2bars  Abmaj7:2bars]

    kick.duck(
        bass,
        keys,
        amount: 0.85,
        release: 80ms,
    )

    at(4bars) {
        keys.lpf.res = 0.65
    }
    every(4bars, at: 3bars) {
        snare.roll(16, dur: 1bar).vel(0.4 -> 1)
    }
}

#drop_b 8bars < #drop {
    bass.cutoff 600hz -> 2.8khz over 8bars #exp
}

song {
    #intro
    #drop
    #drop_b
    marker 5 "Main drop"
    loop 5..13
    hats  13  _
}

live {
    launch: 1bar
    #intro   then #drop
    #drop    x2 then #drop_b
    #drop_b  then stop
}
```

### 4.2 Harmony Timeline, `Voice` Lyric Lines, `.pitch_lock` & `resample(...)`

`harmony [...]` is the one chord timeline every pitched part reads (`pad harmony`, `.follow(harmony, [...])`, `.arp(harmony, ...)`, `.pitch_lock(#chord)`); it is never a track. A `Voice` track sings the notes of its pattern with the words of the lyric line under it (one syllable per note onset; `-` splits syllables, `_` extends the previous one), using the built-in formant engine (`#formant`) or the local `ferrisLM` model (`#flm`). Any track, bus or section is bounced with `resample(...)` and played back through `Sample(...)` or `Granular(...)` (`SPEC.md` §7 and §14.4).

```tona
bpm: 124
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]

lead  = Voice(voice: #nova, model: #flm).reverb(mix: 0.2)
choir = Voice(voice: #choir, vowel: #ooh).pitch_lock(#chord, spread: 0.65, dry: 0.35)
pad   = Saw(voices: 6, attack: 40ms, release: 400ms)

#verse 4bars {
    lead  [ Ab3:2 C4:2  C4:2  Bb3:2  Ab3:2 F3:2  Ab3:4
          | Ab3:2 C4:2  Db4:2 C4:2   Ab3:2 F3:2  Ab3:4
          | C4:2  Eb4:2 Eb4:2 Db4:2  C4:2  Ab3:2 C4:4
          | Bb3:2 G3:2  Bb3:2 C4:2   Bb3:2 G3:2  Bb3:4 ]
        """
        Walk-ing through the ne-on rain
        Search-ing for a mid-night flame
        Hold-ing on to ev-ery spark
        Shin-ing through the af-ter-dark
        """
    choir harmony
    pad   harmony
}
```

```tona
bpm: 124
root: F3
scale: #minor

lead = Saw(cutoff: 1.8khz, decay: 220ms).delay(time: 3/16, mix: 0.2)
pad = PolySynth(
    waveform: #pad,
    voices: 6,
    attack: 40ms,
    release: 400ms,
)

chopped = Sample(resample(lead, dur: 1bar, slices: 16)).tape(0.2)
clouds = Granular(
    resample(pad, dur: 2bars),
    size: 90ms,
    density: 18,
    spray: 0.25,
)

#verse 2bars {
    lead [F3 _ Ab3 _  C4 _ Eb4 _  F4 _ Eb4 _  C4 _ Ab3 _]
    pad  [Fm:1bar  Db:1bar]
}

#chop 2bars {
    chopped [0 1 2 3.rev  4 5 6 7  8 9 10 11  12 13 14 15.rev]
    clouds  [C4:2bars]
}
```
