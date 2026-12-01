# Audio Analysis & Quality Assurance Skill

Guide for automated audio quality testing, acoustic metering, and mix topology linting in Tona.

## What is covered

- Metering standards: EBU R128 Integrated LUFS, Sinc 4x True Peak (dBTP), and Crest Factor
- Defect detection: DC offset, clipping, audio clicks/discontinuities, and phase cancellation
- Multi-device acoustic translation audits via `scripts/analyze_audio.py`
- Static audio graph topology linting (`AudioAnalyzer::lint_graph`)
- Automated regression test assertions in Rust

## Related skills

- [audio_mastering](../audio_mastering/README.md) - Mastering targets, device translation, and mono fold-down
- [mixing_and_routing](../mixing_and_routing/README.md) - Clean DAG routing and bus architectures
