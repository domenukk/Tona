part of 'sample_chop_models.dart';

List<StudioIntent> _buildSampleParameterIntents({
  required TrackId trackId,
  required DeviceId samplerDeviceId,
  DeviceId? filterDeviceId,
  double? startRatio,
  double? endRatio,
  double? pitchSemitones,
  double? cutoffHz,
  double? resonanceQ,
}) {
  final intents = <StudioIntent>[];
  if (startRatio != null) {
    intents.add(
      StudioIntentSetDeviceParam(
        trackId: trackId,
        deviceId: samplerDeviceId,
        paramId: const ParamId(101),
        value: startRatio.clamp(0.0, 0.95),
      ),
    );
  }
  if (endRatio != null) {
    intents.add(
      StudioIntentSetDeviceParam(
        trackId: trackId,
        deviceId: samplerDeviceId,
        paramId: const ParamId(102),
        value: endRatio.clamp(0.05, 1.0),
      ),
    );
  }
  if (pitchSemitones != null) {
    intents.add(
      StudioIntentSetDeviceParam(
        trackId: trackId,
        deviceId: samplerDeviceId,
        paramId: const ParamId(103),
        value: pitchSemitones.clamp(-24.0, 24.0),
      ),
    );
  }
  if (filterDeviceId != null) {
    if (cutoffHz != null) {
      intents.add(
        StudioIntentSetDeviceParam(
          trackId: trackId,
          deviceId: filterDeviceId,
          paramId: const ParamId(1),
          value: cutoffHz.clamp(20.0, 20000.0),
        ),
      );
    }
    if (resonanceQ != null) {
      intents.add(
        StudioIntentSetDeviceParam(
          trackId: trackId,
          deviceId: filterDeviceId,
          paramId: const ParamId(2),
          value: resonanceQ.clamp(0.05, 1.0),
        ),
      );
    }
  }
  return intents;
}

StudioIntent _buildSampleStepIntent({
  required TrackId trackId,
  required int stepIndex,
  required SampleChopStep step,
  int patternIndex = 0,
}) {
  if (step.isRest) {
    return StudioIntentToggleDrumStep(
      trackId: trackId,
      patternIndex: patternIndex,
      voice: 0,
      step: stepIndex,
    );
  }
  return StudioIntentSetDrumStepVelocity(
    trackId: trackId,
    patternIndex: patternIndex,
    voice: step.sliceIndex,
    step: stepIndex,
    velocity: (step.velocity * 127).round().clamp(1, 127),
  );
}

/// A single min/max waveform peak bin representing amplitude envelope and RMS energy (`ML.15`).
@immutable
class WaveformMinMaxPeak {
  const WaveformMinMaxPeak({
    required this.min,
    required this.max,
    required this.rms,
  });

  final double min;
  final double max;
  final double rms;

  Map<String, dynamic> toJson() => <String, dynamic>{
    'min': min,
    'max': max,
    'rms': rms,
  };

  factory WaveformMinMaxPeak.fromJson(Map<String, dynamic> json) {
    return WaveformMinMaxPeak(
      min: (json['min'] as num?)?.toDouble() ?? 0.0,
      max: (json['max'] as num?)?.toDouble() ?? 0.0,
      rms: (json['rms'] as num?)?.toDouble() ?? 0.0,
    );
  }
}

/// Multi-resolution min/max waveform peak pyramids for hardware-accelerated UI rendering (`ML.15`).
@immutable
class MultiResolutionPeaks {
  const MultiResolutionPeaks({
    required this.coarse,
    required this.medium,
    required this.fine,
    this.totalFrames = 0,
    this.sampleRate = 44100,
    this.channels = 1,
  });

  final List<WaveformMinMaxPeak> coarse;
  final List<WaveformMinMaxPeak> medium;
  final List<WaveformMinMaxPeak> fine;
  final int totalFrames;
  final int sampleRate;
  final int channels;

  static MultiResolutionPeaks fromPcm(
    List<double> pcm, {
    int channels = 1,
    int sampleRate = 44100,
  }) {
    return MultiResolutionPeaks(
      coarse: _computeBins(pcm, 64),
      medium: _computeBins(pcm, 256),
      fine: _computeBins(pcm, 1024),
      totalFrames: pcm.length ~/ (channels > 0 ? channels : 1),
      sampleRate: sampleRate,
      channels: channels,
    );
  }

  static List<WaveformMinMaxPeak> _computeBins(List<double> pcm, int numBins) {
    if (pcm.isEmpty || numBins <= 0) return const <WaveformMinMaxPeak>[];
    final bins = numBins.clamp(1, pcm.length);
    final framesPerBin = pcm.length / bins;
    final result = <WaveformMinMaxPeak>[];

    for (int b = 0; b < bins; b++) {
      final start = (b * framesPerBin).floor();
      final end = (((b + 1) * framesPerBin).ceil()).clamp(
        start + 1,
        pcm.length,
      );
      double minVal = 0.0;
      double maxVal = 0.0;
      double sumSq = 0.0;
      int count = 0;

      for (int i = start; i < end; i++) {
        final v = pcm[i];
        if (v < minVal) minVal = v;
        if (v > maxVal) maxVal = v;
        sumSq += v * v;
        count++;
      }

      final rms = count > 0 ? math.sqrt(sumSq / count) : 0.0;
      result.add(
        WaveformMinMaxPeak(
          min: minVal.clamp(-1.0, 0.0),
          max: maxVal.clamp(0.0, 1.0),
          rms: rms.clamp(0.0, 1.0),
        ),
      );
    }
    return result;
  }
}
