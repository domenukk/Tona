# dummy_clap

Minimal raw C-ABI CLAP instrument plugin fixture (`com.example.dummy_clap`) used by `tonband` and `tonalang` integration tests.

- Built directly on `clap-sys` (`MIT OR Apache-2.0`) with zero external plugin framework dependencies
- Exports `clap_entry`, `clap.audio-ports` (mono main in/out), and `clap.note-ports`
- Synthesizes a pitch-tracked sine wave driven by CLAP note and MIDI events

```bash
cargo build -p dummy_clap
```
