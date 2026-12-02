# The Prometheus Lattice (`examples/prometheus_lattice/`)

Modular 11-movement multi-file Tona composition sharing one studio mixing console and one leitmotif library across eleven contrasting movements. All themes are original; the only quotations are two labelled public-domain fragments (a Bach toccata figure in movement VI and a Beethoven rhythm in movement X).

## Running

```sh
# Render and analyze the full 11-movement composition
cargo run --release -p tonalang --bin tona-render -- examples/prometheus_lattice/prometheus_lattice_epos.tona -o /tmp/prometheus.wav --analyze

# Render any individual movement on its own
cargo run --release -p tonalang --bin tona-render -- examples/prometheus_lattice/movements/10_grand_synthesis.tona -o /tmp/mvt10.wav --analyze
```

## Shared Libraries & Entry Point

| File                                                             | Role              | BPM | Key / Scale | Tona Features Demonstrated                                                            |
| :--------------------------------------------------------------- | :---------------- | :-: | :---------- | :------------------------------------------------------------------------------------ |
| [`prometheus_lattice_epos.tona`](./prometheus_lattice_epos.tona) | Suite Entry Point | 112 | D2 dorian   | Top-level `use` orchestration importing `lib/` and all 11 movements in sequence       |
| [`lib/leitmotifs.tona`](./lib/leitmotifs.tona)                   | Motif Library     |  —  | —           | Shared 4-bar chord progressions, basslines, melodic cells, and velocity/gate contours |
| [`lib/mix_console.tona`](./lib/mix_console.tona)                 | Studio Console    |  —  | —           | Shared hybrid instrument rack, 3-plane bus routing, sidechains, and master chain      |

## Movements

| File                                                                                 | Genre / Style                | BPM | Key / Scale | Tona Features Demonstrated                                                             |
| :----------------------------------------------------------------------------------- | :--------------------------- | :-: | :---------- | :------------------------------------------------------------------------------------- |
| [`movements/01_tintinnabuli_tears.tona`](./movements/01_tintinnabuli_tears.tona)     | Ambient Bell Triads          |  94 | D2 dorian   | Harp arpeggios, felted piano, bourdon bell, and cinematic analog brass swells          |
| [`movements/02_prism_sequencer.tona`](./movements/02_prism_sequencer.tona)           | Analog Sequencer Space Music | 106 | D2 dorian   | Analog sequencer arpeggios, phaser strings, and continuous tempo/section morphs        |
| [`movements/03_selva_de_bronce.tona`](./movements/03_selva_de_bronce.tona)           | Tropical Downtempo Cumbia    |  95 | A1 dorian   | Cumbia percussion, marimba, nylon pluck, and dub bass                                  |
| [`movements/04_rain_on_the_tines.tona`](./movements/04_rain_on_the_tines.tona)       | Chillhop / Boom-Bap          |  94 | F1 dorian   | Swung pocket, warm tine electric piano, vibraphone, and upright bass                   |
| [`movements/05_speakeasy_hyperdrive.tona`](./movements/05_speakeasy_hyperdrive.tona) | Electro-Swing / Nu-Disco     | 124 | D2 dorian   | Walking bass and brass stabs morphing into filter house                                |
| [`movements/06_cross_and_toccata.tona`](./movements/06_cross_and_toccata.tona)       | Baroque Electro              | 128 | F#1 minor   | Organ toccata figures (public-domain Bach quotation) layered over overdriven funk bass |
| [`movements/07_0xedge0_furnace.tona`](./movements/07_0xedge0_furnace.tona)           | Warehouse Acid Techno        | 135 | D1 phrygian | 4/4 rumble kick, resonant acid bassline, and industrial rave stabs                     |
| [`movements/08_fractured_lattice.tona`](./movements/08_fractured_lattice.tona)       | Chamber IDM                  | 118 | D2 minor    | Polymetric percussion lattices paired with intimate chamber piano                      |
| [`movements/09_timeless_pendulum.tona`](./movements/09_timeless_pendulum.tona)       | Atmospheric Drum & Bass      | 170 | C1 minor    | Sliced breakbeat, gliding detuned bass, and liquid pads                                |
| [`movements/10_grand_synthesis.tona`](./movements/10_grand_synthesis.tona)           | Progressive Symphonic        | 124 | D2 minor    | 16th-note plucks, orchestral strings/horns, and full-ensemble climax                   |
| [`movements/11_stille_im_silizium.tona`](./movements/11_stille_im_silizium.tona)     | Meditative Post-Classical    |  88 | D2 lydian   | D-Lydian piano, solo cello, choir pad, and shimmer decay                               |
