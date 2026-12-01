# Noise

The **Noise** module generates white noise.

## Ports

- **`color`**: Noise Color (Optional Control). 0.0=Red, 0.5=White, 1.0=Blue/Violet.
- **`midi`**: Note gate (Optional MIDI). When notes are sequenced, each note opens the noise.
- **`out`**: Audio Output (Mandatory).

## Parameters

- **color**: Adjusts the spectral balance of the noise from low-frequency (Red/Brown) to high-frequency (Blue).
- **attack**: Gate fade-in time when note-driven (default 5 ms).
- **release**: Gate fade-out time after the last note ends (default 80 ms).

## Description

White noise contains all frequencies with equal intensity. It is useful for creating percussion sounds (snares, hi-hats), wind effects, or as a modulation source.

Without notes the noise runs continuously. As a sequenced track (for example a riser `riser [C5:8.bars]`) it only sounds while notes are held, scaled by velocity, so it stays silent in sections where it has no pattern.

## Inputs

- **`color`**: Noise Color: 0.0=Brown/Red, 0.25=Pink, 0.5=White, 0.75=Blue, 1.0=Violet, 2.0=Crackle
- **`midi`**: Note gate: notes open the noise with an attack/release envelope

## Outputs

- **`out`**: Audio Output
