import 'package:flutter/foundation.dart';

/// The 4 primary magnetic docking zones + detached floating window stage.
enum DockZoneId {
  leftBrowser,
  centerStage,
  rightInspectorCollab,
  bottomDetailPrimary,
  bottomDetailSecondary,
  detachedFloatingWindow;

  static const DockZoneId leftZone = DockZoneId.leftBrowser;
  static const DockZoneId centerZone = DockZoneId.centerStage;
  static const DockZoneId rightZone = DockZoneId.rightInspectorCollab;
  static const DockZoneId bottomZone = DockZoneId.bottomDetailSecondary;
}

typedef DockingWorkspaceState = DockingLayoutEngine;

/// Studio panels that can be docked, swapped, or popped out to secondary monitors.
enum StudioPanelId {
  moduleAndSampleBrowser('Browser & Library'),
  arrangementTimeline('Arrangement Timeline'),
  sessionClipMatrix('Session Clip Matrix'),
  inPlaceArrangementMixer('In-Place Mixer'),
  fullMixerConsole('64-Ch Mixer Console'),
  pianoRollEditor('Piano Roll Studio'),
  samplerChopAndWarpEditor('Sampler & Warp Studio'),
  trackDeviceChainRack('Track Device Chain'),
  tonaScriptCodeDrawer('Tona Code Drawer'),
  gpuVisualizerAndPunchInDeck('16-Preset GPU Visualizer & FX'),
  collabChatAndCommentThreads('Collab Chat & Audio Pins'),
  aiCoProducerAndBootstrap('AI Co-Producer');

  const StudioPanelId(this.displayName);
  final String displayName;
}

/// 5 instant task-focused workspace layout presets (`⌘F1 .. ⌘F5`).
enum WorkspaceLayoutPreset {
  arrangerFocus('Arranger Focus'),
  mixAndMasterFocus('Mix & Master Focus'),
  sampleAndChopFocus('Sample & Chop Focus'),
  livePerformanceFocus('Live Performance Focus'),
  codeAndAstFocus('Code Focus');

  const WorkspaceLayoutPreset(this.label);
  final String label;
}

/// 4 clean tabs on the Right Context Side-Dock: Code, Inspector, AI, History.
enum RightDockTab {
  code('Code', 'Tona Editor'),
  inspector('Inspector', 'Context Inspector'),
  ai('AI', 'Co-Producer Chat'),
  history('History', 'Timeline & Snapshots');

  const RightDockTab(this.label, this.tooltip);
  final String label;
  final String tooltip;
}

/// 4-Zone Proportional Docking Layout & Multi-Monitor Stage Manager (`Track Group AJ`).
class DockingLayoutEngine extends ChangeNotifier {
  DockingLayoutEngine() {
    applyPreset(WorkspaceLayoutPreset.arrangerFocus);
  }

  static const double minLeftWidth = 180.0;
  static const double maxLeftWidth = 420.0;
  static const double defaultLeftWidth = 228.0;

  static const double minRightWidth = 280.0;
  static const double maxRightWidth = 480.0;
  static const double defaultRightWidth = 320.0;

  static const double minBottomHeight = 140.0;
  static const double maxBottomHeight = 560.0;
  static const double defaultBottomHeight = 260.0;

  static const double minCodeSplitRatio = 0.25;
  static const double maxCodeSplitRatio = 0.78;
  static const double defaultCodeSplitRatio = 0.58;

  WorkspaceLayoutPreset _activePreset = WorkspaceLayoutPreset.arrangerFocus;
  double _leftWidth = defaultLeftWidth;
  double _rightWidth = defaultRightWidth;
  double _bottomHeight = defaultBottomHeight;
  double _codeSplitRatio = defaultCodeSplitRatio;
  bool _isLeftCollapsed = true;
  bool _isTabletLeftOpen = false;
  bool _isRightCollapsed = true;
  bool _isBottomCollapsed = false;
  bool _isDraggingSplitter = false;
  RightDockTab _activeRightDockTab = RightDockTab.inspector;

  final Map<StudioPanelId, DockZoneId> _panelZones =
      <StudioPanelId, DockZoneId>{};
  final Map<StudioPanelId, DockZoneId> _previousHomeZones =
      <StudioPanelId, DockZoneId>{};

  WorkspaceLayoutPreset get activePreset => _activePreset;
  double get leftWidth => _leftWidth;
  double get rightWidth => _rightWidth;
  double get bottomHeight => _bottomHeight;
  double get codeSplitRatio => _codeSplitRatio;
  bool get isLeftCollapsed => _isLeftCollapsed;
  bool get isTabletLeftOpen => _isTabletLeftOpen;
  bool get isRightCollapsed => _isRightCollapsed;
  bool get isBottomCollapsed => _isBottomCollapsed;
  bool get isDraggingSplitter => _isDraggingSplitter;
  RightDockTab get activeRightDockTab => _activeRightDockTab;

  void setDraggingSplitter(bool active) {
    if (_isDraggingSplitter == active) return;
    _isDraggingSplitter = active;
    if (!active) {
      notifyListeners();
    }
  }

  double resolveLeftWidth({
    required double desktopWidth,
    required bool isRightOpen,
  }) {
    final upper =
        (desktopWidth.isFinite && desktopWidth < 1380.0 && isRightOpen)
            ? (desktopWidth - 1084.0).clamp(minLeftWidth, 204.0)
            : maxLeftWidth;
    return _leftWidth.clamp(minLeftWidth, upper);
  }

  double resolveRightWidth({
    required double desktopWidth,
    required bool isLeftOpen,
  }) {
    final upper =
        (desktopWidth.isFinite && desktopWidth < 1380.0 && isLeftOpen)
            ? (desktopWidth - 1000.0).clamp(minRightWidth, 300.0)
            : maxRightWidth;
    return _rightWidth.clamp(minRightWidth, upper);
  }

  void setActiveRightDockTab(RightDockTab tab) {
    _activeRightDockTab = tab;
    _isRightCollapsed = false;
    notifyListeners();
  }

  void toggleRightDockTab(RightDockTab tab) {
    if (!_isRightCollapsed && _activeRightDockTab == tab) {
      _isRightCollapsed = true;
    } else {
      _activeRightDockTab = tab;
      _isRightCollapsed = false;
    }
    notifyListeners();
  }

  void toggleRightDock() {
    _isRightCollapsed = !_isRightCollapsed;
    notifyListeners();
  }

  void openRightDock([RightDockTab? tab]) {
    if (tab != null) {
      _activeRightDockTab = tab;
    }
    _isRightCollapsed = false;
    notifyListeners();
  }

  void closeRightDock() {
    _isRightCollapsed = true;
    notifyListeners();
  }

  void setRightCollapsed(bool collapsed) {
    _isRightCollapsed = collapsed;
    notifyListeners();
  }

  void setLeftCollapsed(bool collapsed) {
    _isLeftCollapsed = collapsed;
    if (collapsed) _isTabletLeftOpen = false;
    notifyListeners();
  }

  void toggleLeftCollapsed() {
    _isLeftCollapsed = !_isLeftCollapsed;
    _isTabletLeftOpen = !_isTabletLeftOpen;
    notifyListeners();
  }

  void setTabletLeftOpen(bool open) {
    _isTabletLeftOpen = open;
    _isLeftCollapsed = !open;
    notifyListeners();
  }

  void toggleTabletLeftOpen() => setTabletLeftOpen(!_isTabletLeftOpen);

  bool isBrowserOpenForWidth(double width) =>
      width <= 1024.0 ? _isTabletLeftOpen : !_isLeftCollapsed;

  void toggleBrowserForWidth(double width) {
    if (width <= 1024.0) {
      toggleTabletLeftOpen();
    } else {
      toggleLeftCollapsed();
    }
  }

  void setBottomCollapsed(bool collapsed) {
    _isBottomCollapsed = collapsed;
    notifyListeners();
  }

  void toggleBottomCollapsed() {
    _isBottomCollapsed = !_isBottomCollapsed;
    notifyListeners();
  }

  DockZoneId zoneForPanel(StudioPanelId panel) =>
      _panelZones[panel] ?? DockZoneId.bottomDetailPrimary;

  List<StudioPanelId> panelsInZone(DockZoneId zone) => _panelZones.entries
      .where((MapEntry<StudioPanelId, DockZoneId> e) => e.value == zone)
      .map((MapEntry<StudioPanelId, DockZoneId> e) => e.key)
      .toList(growable: false);

  void resizeLeftZone(double newWidth) {
    _leftWidth = newWidth.clamp(minLeftWidth, maxLeftWidth);
    notifyListeners();
  }

  void resizeRightZone(double newWidth) {
    _rightWidth = newWidth.clamp(minRightWidth, maxRightWidth);
    notifyListeners();
  }

  void resizeBottomZone(double newHeight) {
    _bottomHeight = newHeight.clamp(minBottomHeight, maxBottomHeight);
    notifyListeners();
  }

  /// Sets the horizontal timeline-to-code split ratio (`[minCodeSplitRatio, maxCodeSplitRatio]`).
  void setCodeSplitRatio(double ratio) {
    if (!ratio.isFinite) return;
    final clamped = ratio.clamp(minCodeSplitRatio, maxCodeSplitRatio);
    if ((_codeSplitRatio - clamped).abs() < 1e-4) return;
    _codeSplitRatio = clamped;
    notifyListeners();
  }

  /// Adjusts the timeline/code horizontal split by [deltaPx] relative to [totalWidth].
  void resizeCodeTimelineSplit({
    required double deltaPx,
    required double totalWidth,
  }) {
    if (!deltaPx.isFinite || !totalWidth.isFinite || totalWidth <= 0.0) return;
    setCodeSplitRatio(_codeSplitRatio + deltaPx / totalWidth);
  }

  void resetSplitterDefaults() {
    _leftWidth = defaultLeftWidth;
    _rightWidth = defaultRightWidth;
    _bottomHeight = defaultBottomHeight;
    _codeSplitRatio = defaultCodeSplitRatio;
    notifyListeners();
  }

  /// Moves [panel] into [targetZone] via magnetic drag-and-drop.
  void dockPanel(StudioPanelId panel, DockZoneId targetZone) {
    _panelZones[panel] = targetZone;
    notifyListeners();
  }

  /// Pops out [panel] into a secondary OS/Browser floating window (`⌥⌘W`), recording
  /// its previous home zone so closing the floating window re-docks it automatically.
  void popOutFloatingWindow(StudioPanelId panel) {
    final current = zoneForPanel(panel);
    if (current != DockZoneId.detachedFloatingWindow) {
      _previousHomeZones[panel] = current;
    }
    _panelZones[panel] = DockZoneId.detachedFloatingWindow;
    notifyListeners();
  }

  /// Returns true if [panel] is currently popped out to a detached floating window.
  bool isPanelPoppedOut(StudioPanelId panel) =>
      zoneForPanel(panel) == DockZoneId.detachedFloatingWindow;

  /// Closes a popped-out floating window and restores [panel] to its previous home zone.
  void closeFloatingWindowAndRedock(StudioPanelId panel) {
    final home =
        _previousHomeZones.remove(panel) ?? DockZoneId.bottomDetailPrimary;
    _panelZones[panel] = home;
    notifyListeners();
  }

  void applyPreset(WorkspaceLayoutPreset preset) {
    _activePreset = preset;
    _panelZones
      ..clear()
      ..addAll(<StudioPanelId, DockZoneId>{
        StudioPanelId.moduleAndSampleBrowser: DockZoneId.leftBrowser,
        StudioPanelId.arrangementTimeline: DockZoneId.centerStage,
        StudioPanelId.inPlaceArrangementMixer: DockZoneId.centerStage,
        StudioPanelId.pianoRollEditor: DockZoneId.bottomDetailPrimary,
        StudioPanelId.samplerChopAndWarpEditor: DockZoneId.bottomDetailPrimary,
        StudioPanelId.trackDeviceChainRack: DockZoneId.bottomDetailSecondary,
        StudioPanelId.tonaScriptCodeDrawer: DockZoneId.bottomDetailSecondary,
        StudioPanelId.collabChatAndCommentThreads:
            DockZoneId.rightInspectorCollab,
        StudioPanelId.aiCoProducerAndBootstrap: DockZoneId.rightInspectorCollab,
        StudioPanelId.gpuVisualizerAndPunchInDeck:
            DockZoneId.bottomDetailPrimary,
        StudioPanelId.sessionClipMatrix: DockZoneId.centerStage,
        StudioPanelId.fullMixerConsole: DockZoneId.bottomDetailPrimary,
      });

    switch (preset) {
      case WorkspaceLayoutPreset.arrangerFocus:
        _isLeftCollapsed = true;
        _isRightCollapsed = true;
        _isBottomCollapsed = false;
      case WorkspaceLayoutPreset.mixAndMasterFocus:
        _isLeftCollapsed = true;
        _isRightCollapsed = false;
        _isBottomCollapsed = false;
        _bottomHeight = 360.0;
      case WorkspaceLayoutPreset.sampleAndChopFocus:
        _isLeftCollapsed = false;
        _isRightCollapsed = false;
        _isBottomCollapsed = false;
      case WorkspaceLayoutPreset.livePerformanceFocus:
        _isLeftCollapsed = true;
        _isRightCollapsed = false;
        _isBottomCollapsed = false;
        popOutFloatingWindow(StudioPanelId.gpuVisualizerAndPunchInDeck);
      case WorkspaceLayoutPreset.codeAndAstFocus:
        _isLeftCollapsed = false;
        _isRightCollapsed = false;
        _isBottomCollapsed = false;
        _bottomHeight = 400.0;
    }
    _isTabletLeftOpen = false;
    notifyListeners();
  }
}
