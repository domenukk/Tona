part of 'tona_studio_controller.dart';

extension TonaStudioControllerAccessorsExt on TonaStudioController {
  // Public Properties
  String get sourceCode => _sourceCode;
  int get revision => _revision;
  String get sha256Hex => _sha256Hex;
  TonaDocumentLens get lens => _lens;
  RuntimeTelemetryFrame get telemetry => _telemetry;
  List<TouchCompletionItem> get completions => _completions;
  List<ModuleCatalogEntry> get moduleCatalog => _moduleCatalog;
  List<String> get supportedScales => _supportedScales;
  List<TonaPresetEntry> get presets => _presets;
  StudioWorkbenchTab get activeTab => _activeTab;
  int get selectedMelodicSequenceIndex => _selectedMelodicSequenceIndex;
  int get selectedDrumPatternIndex => _selectedDrumPatternIndex;
  String? get selectedInstrumentId => _selectedInstrumentId;
  String? get selectedArrangementTrackId =>
      (_selectedInstrumentId != null &&
              arrangementTrackStrips.any(
                (t) => t.trackId == _selectedInstrumentId,
              ))
          ? _selectedInstrumentId
          : (arrangementTrackStrips.isNotEmpty
              ? arrangementTrackStrips.first.trackId
              : null);
  int get cursorByteOffset => _cursorByteOffset;
  int get activeLineNumber => _activeLineNumber;
  bool get scaleLockEnabled => _scaleLockEnabled;
  bool get inCodeLineFilterEnabled => _inCodeLineFilterEnabled;
  String? get lastStatusBanner => _lastStatusBanner;
  void setStatusBanner(String? value) {
    _pendingSlidieBannerOverride = null;
    _lastStatusBanner = value;
    notifyStudioChanged();
  }

  String get activeTrackFile => _activeTrackFile;
  List<String> get workspaceTrackFiles =>
      List<String>.unmodifiable(_workspaceTrackFiles);
  Map<String, String> get trackFileSources =>
      Map<String, String>.unmodifiable(_workspaceFileSources);
  String get activeFileSourceCode => trackFileSource(_activeTrackFile);
  bool get dualStackedDetailVisible => _dualStackedDetailVisible;
  bool get codeDrawerVisible => _codeDrawerVisible;
  bool get leftBrowserVisible => _leftBrowserVisible;
  void toggleLeftBrowser() {
    _leftBrowserVisible = !_leftBrowserVisible;
    _notifyBareListeners();
  }

  void updateSaveState(SaveState state) {
    saveStateNotifier.value = state;
    _notifyBareListeners();
  }

  int get outboxCount =>
      saveState is SaveStateOfflinePending
          ? (saveState as SaveStateOfflinePending).outboxCount
          : 0;
  String get storageBackend => preferencesViewModel.storageBackend;
  bool get isOfflineSession => preferencesViewModel.isOfflineSession;
  DateTime? get lastServerSyncTimestamp => _lastServerSyncAt;
  String get lastServerSyncFormatted {
    final ts = _lastServerSyncAt;
    if (ts == null) return 'Never';
    final elapsed = DateTime.now().difference(ts);
    if (elapsed.inSeconds < 10) return 'Just now';
    if (elapsed.inSeconds < 60) return '${elapsed.inSeconds}s ago';
    if (elapsed.inMinutes < 60) return '${elapsed.inMinutes}m ago';
    return '${elapsed.inHours}h ago';
  }

  void recordServerSync([DateTime? timestamp]) {
    _lastServerSyncAt = timestamp ?? DateTime.now();
  }

  ValueListenable<double> get playheadBeatNotifier =>
      transport.playheadBeatNotifier;

  /// Registers the active code editor's pending debounce-compile flush hook (`M40.10`).
  void registerPendingEditorFlush(VoidCallback? callback) {
    _pendingEditorFlushCallback = callback;
  }

  /// Synchronously flushes any pending debounced code editor edits before transport start (`M40.10`).
  void flushPendingEditorChanges() {
    _pendingEditorFlushCallback?.call();
  }

  /// Whether the user's literal buffer for [path] is still in sync with `main.tona`.
  bool _isUserStemBufferCurrent(String path) =>
      _workspaceFileSources.containsKey(path) &&
      _stemBufferMainSnapshots[path] == _sourceCode;

  /// Stores a workspace lane source unless the user's literal buffer for
  /// [path] is still current (see [_stemBufferMainSnapshots]).
  void _storeProjectedTrackSource(String path, String projected) {
    if (_isUserStemBufferCurrent(path)) return;
    _stemBufferMainSnapshots.remove(path);
    _workspaceFileSources[path] = projected;
  }

  void _handleBridgeMessage(Map<String, dynamic> resp) {
    if (_isDisposed) return;
    _applyBridgeResponse(TonaStudioController._normalizeBridgeResponse(resp));
  }
}
