part of 'bottom_detail_tray.dart';

/// The 5 exclusive tabs of the single Bottom Detail Tray (`Track M2.4`).
enum BottomDetailTab {
  devices('Devices', TonaIcon.sliders),
  pattern('Pattern', TonaIcon.grid),
  audio('Audio', TonaIcon.waveform),
  video('Video', TonaIcon.monitor),
  automation('Automation', TonaIcon.timeline);

  const BottomDetailTab(this.label, this.icon);
  final String label;
  final TonaIcon icon;
}

/// Sub-modes for the context-aware Pattern tab sequencer.
enum PatternSubMode {
  pianoRoll('Piano Roll'),
  drumMatrix('Drum Matrix');

  const PatternSubMode(this.label);
  final String label;
}

/// Inferred clip category for auto-following clip selection.
enum ClipDetailType { drum, melodic, audio, video }

/// Curve interpolation type for automation points.
enum AutomationCurveType {
  linear('linear', 'Linear'),
  exponential('exponential', 'Exp'),
  sCurve('s_curve', 'S-Curve');

  const AutomationCurveType(this.id, this.label);
  final String id, label;
}

/// Immutable breakpoint data model for multi-lane automation editing.
@immutable
class AutomationCurvePoint {
  const AutomationCurvePoint({
    required this.beat,
    required this.value,
    this.curveType = '#smooth',
    this.tension = 0.0,
  });
  final double beat, value, tension;
  final String curveType;

  AutomationCurvePoint copyWith({
    double? beat,
    double? value,
    String? curveType,
    double? tension,
  }) => AutomationCurvePoint(
    beat: beat ?? this.beat,
    value: value ?? this.value,
    curveType: curveType ?? this.curveType,
    tension: tension ?? this.tension,
  );
}

/// State controller for managing Bottom Detail Tray mode, height, and selection auto-follow.
class BottomDetailTrayController extends ChangeNotifier {
  BottomDetailTrayController({
    BottomDetailTab initialTab = BottomDetailTab.devices,
    PatternSubMode initialPatternMode = PatternSubMode.pianoRoll,
    bool initialExpanded = true,
    double initialHeight = 240.0,
  }) : _activeTab = initialTab,
       _patternSubMode = initialPatternMode,
       _isExpanded = initialExpanded,
       _height = initialHeight.clamp(minHeight, maxHeight);

  static const double minHeight = 180.0;
  static const double maxHeight = 420.0;
  static const double defaultHeight = 240.0;

  BottomDetailTab _activeTab;
  PatternSubMode _patternSubMode;
  bool _isExpanded;
  double _height;

  BottomDetailTab get activeTab => _activeTab;
  PatternSubMode get patternSubMode => _patternSubMode;
  bool get isExpanded => _isExpanded;
  double get height => _height;

  void setTab(BottomDetailTab tab) {
    if (_activeTab == tab && _isExpanded) return;
    _activeTab = tab;
    _isExpanded = true;
    notifyListeners();
  }

  void setPatternSubMode(PatternSubMode mode) {
    _patternSubMode = mode;
    _activeTab = BottomDetailTab.pattern;
    _isExpanded = true;
    notifyListeners();
  }

  void toggleExpanded() {
    _isExpanded = !_isExpanded;
    notifyListeners();
  }

  void setExpanded(bool expanded) {
    if (_isExpanded == expanded) return;
    _isExpanded = expanded;
    notifyListeners();
  }

  void setHeight(double newHeight) {
    final clamped = newHeight.clamp(minHeight, maxHeight);
    if ((_height - clamped).abs() < 0.001) return;
    _height = clamped;
    notifyListeners();
  }

  void selectTrack(String trackId) => setTab(BottomDetailTab.devices);
  void selectDevice(String deviceId) => setTab(BottomDetailTab.devices);
  void selectVideoClip(String clipId) => setTab(BottomDetailTab.video);

  void openClip(String clipId, {String? trackId, ClipDetailType? type}) {
    final effectiveType = type ?? inferClipType(clipId, trackId);
    switch (effectiveType) {
      case ClipDetailType.drum:
        _patternSubMode = PatternSubMode.drumMatrix;
        setTab(BottomDetailTab.pattern);
      case ClipDetailType.melodic:
        _patternSubMode = PatternSubMode.pianoRoll;
        setTab(BottomDetailTab.pattern);
      case ClipDetailType.audio:
        setTab(BottomDetailTab.audio);
      case ClipDetailType.video:
        setTab(BottomDetailTab.video);
    }
  }

  static ClipDetailType inferClipType(String clipId, String? trackId) {
    final combined = '${clipId.toLowerCase()} ${trackId?.toLowerCase() ?? ''}';
    if (combined.contains('video') ||
        combined.contains('visual') ||
        combined.contains('shader')) {
      return ClipDetailType.video;
    }
    if (combined.contains('audio') ||
        combined.contains('sample') ||
        combined.contains('chop') ||
        combined.contains('.wav')) {
      return ClipDetailType.audio;
    }
    final isClapOrVstPlugin =
        combined.contains('clap_instrument') ||
        combined.contains('tonarack_clap') ||
        combined.contains('clap_plugin') ||
        combined.contains('clapplugin') ||
        combined.contains('.clap') ||
        combined.contains('vst3') ||
        combined.contains('.vst');
    if (isClapOrVstPlugin) {
      return ClipDetailType.melodic;
    }
    if (combined.contains('drum') ||
        combined.contains('beat') ||
        combined.contains('perc') ||
        combined.contains('amen') ||
        combined.contains('break') ||
        combined.contains('kick') ||
        combined.contains('snare') ||
        combined.contains('hat') ||
        combined.contains('clap')) {
      return ClipDetailType.drum;
    }
    return ClipDetailType.melodic;
  }
}
