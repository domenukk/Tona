# Audio Mastering & Playback Translation

Audio mastering guidelines, device profiles, and telemetry tools for Tona music projects.

## Overview

Tracks sound different across club PAs, laptop speakers, phone speakers, and headphones. This skill explains how to balance low-end punch, mono compatibility, and dynamic range without sacrificing artistic freedom or forcing one-size-fits-all mastering rules.

## Tools

Run multi-device audio analysis:

```bash
python3 scripts/analyze_audio.py <audio.wav> --device-check --target club
```

Render acoustic simulations to audition on your machine:

```bash
# Preview laptop playback:
python3 scripts/analyze_audio.py <audio.wav> --simulate-device laptop --sim-out /tmp/laptop.wav

# Preview mono downmix (phone speaker / social media):
python3 scripts/analyze_audio.py <audio.wav> --simulate-device mono --sim-out /tmp/mono.wav
```
