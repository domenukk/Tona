/// Playback state of an individual track in Live Session View (`M39.7`).
enum LiveTrackSlotMode {
  /// Track follows the `song { }` arrangement timeline normally.
  arrangement,

  /// Track is independently playing a specific section/scene clip slot.
  playingClip,

  /// Track has a section/scene clip slot queued for the next quantized boundary.
  queuedClip,

  /// Track is explicitly stopped in Session View while sibling tracks keep playing.
  stopped,
}

/// Distinct scene follow-action presets matching Rust `FollowAction` (`M39.7`).
enum LiveSceneFollowActionPreset {
  next('Next', 'next'),
  repeat('Repeat', 'repeat'),
  random('Random', 'random'),
  first('First', 'first'),
  stop('Stop', 'stop'),
  back('Back', 'back');

  const LiveSceneFollowActionPreset(this.label, this.scriptToken);

  final String label;
  final String scriptToken;

  LiveSceneFollowActionPreset get nextPreset =>
      LiveSceneFollowActionPreset.values[(index + 1) %
          LiveSceneFollowActionPreset.values.length];

  static LiveSceneFollowActionPreset? tryFromLabel(String raw) {
    final clean = raw.trim().toLowerCase();
    final stripped =
        clean.startsWith('then ') ? clean.substring(5).trim() : clean;
    for (final preset in LiveSceneFollowActionPreset.values) {
      if (preset.scriptToken == stripped ||
          preset.label.toLowerCase() == stripped) {
        return preset;
      }
    }
    return null;
  }
}

/// Immutable independent per-track session slot state (`M39.7`).
class LiveTrackSessionState {
  const LiveTrackSessionState({
    this.mode = LiveTrackSlotMode.arrangement,
    this.activeSceneIndex,
    this.activeSectionName,
    this.queuedSceneIndex,
    this.queuedSectionName,
    this.queuedLaunchBeat,
  });

  static const LiveTrackSessionState arrangement = LiveTrackSessionState();

  final LiveTrackSlotMode mode;
  final int? activeSceneIndex;
  final String? activeSectionName;
  final int? queuedSceneIndex;
  final String? queuedSectionName;
  final double? queuedLaunchBeat;

  bool get isOverridden =>
      mode != LiveTrackSlotMode.arrangement || queuedSceneIndex != null;

  bool get isStopped => mode == LiveTrackSlotMode.stopped;

  bool isSlotPlaying(int sceneIndex) =>
      mode == LiveTrackSlotMode.playingClip && activeSceneIndex == sceneIndex;

  bool isSlotQueued(int sceneIndex) =>
      (mode == LiveTrackSlotMode.queuedClip &&
          queuedSceneIndex == sceneIndex) ||
      queuedSceneIndex == sceneIndex;

  LiveTrackSessionState copyWith({
    LiveTrackSlotMode? mode,
    int? activeSceneIndex,
    bool clearActiveScene = false,
    String? activeSectionName,
    int? queuedSceneIndex,
    bool clearQueuedScene = false,
    String? queuedSectionName,
    double? queuedLaunchBeat,
  }) {
    return LiveTrackSessionState(
      mode: mode ?? this.mode,
      activeSceneIndex:
          clearActiveScene ? null : (activeSceneIndex ?? this.activeSceneIndex),
      activeSectionName:
          clearActiveScene
              ? null
              : (activeSectionName ?? this.activeSectionName),
      queuedSceneIndex:
          clearQueuedScene ? null : (queuedSceneIndex ?? this.queuedSceneIndex),
      queuedSectionName:
          clearQueuedScene
              ? null
              : (queuedSectionName ?? this.queuedSectionName),
      queuedLaunchBeat:
          clearQueuedScene ? null : (queuedLaunchBeat ?? this.queuedLaunchBeat),
    );
  }
}

/// Captured live session clip/scene span recorded while Session Record is armed (`SPEC.md` §16.3).
class LiveSessionRecordedSpan {
  const LiveSessionRecordedSpan({
    required this.trackId,
    required this.sectionName,
    required this.startBeat,
    required this.durationBeats,
  });

  final String trackId;
  final String sectionName;
  final double startBeat;
  final double durationBeats;

  Map<String, Object> toJson() => <String, Object>{
    'track_name': trackId,
    'section_name': sectionName,
    'start_beat': startBeat,
    'duration_beats': durationBeats,
  };
}

/// Formats a 0-based beat position into a 1-based `bar` or `bar.beat` display label for UI tooltips.
String formatLiveBarPosition(double beat, {double beatsPerBar = 4.0}) {
  final bpb = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
  final clamped = beat < 0.0 ? 0.0 : beat;
  final barZero = ((clamped + 1.0e-6) / bpb).floor();
  final barOne = barZero + 1;
  final remBeats = clamped - barZero * bpb;
  if (remBeats <= 0.05) {
    return '$barOne';
  }
  final maxBeat = bpb.ceil();
  final beatInBar = (remBeats.round() + 1).clamp(1, maxBeat);
  return beatInBar <= 1 ? '$barOne' : '$barOne.$beatInBar';
}
