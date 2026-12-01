# dummy_vst3

A minimal VST3 audio plugin for testing. Implements the VST3 COM interfaces directly (without a framework) to produce a sine wave, used for integration testing of the VST3 hosting pipeline.

## Features

- Raw VST3 COM vtable implementation (`IPluginFactory`, `IComponent`, `IAudioProcessor`)
- Sine wave audio generation at 440 Hz
- Minimal but correct VST3 lifecycle support
- Used by integration tests in `tonarack`, `tonband`, and `tonband-plugin-host`

## Build

```bash
cargo build -p dummy_vst3
```

Produces a `cdylib` shared library loadable by any VST3 host.
