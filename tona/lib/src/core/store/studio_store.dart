import 'package:flutter/foundation.dart';

import '../protocol/studio_protocol.g.dart';

/// Aliases matching TODO.md §MC.6 slice specifications.
typedef MixerSlice = TracksMixerSlice;
typedef EditorSlice = PatternEditorSlice;
typedef AiChatSlice = AgentChatSlice;

/// Lightweight mapped [ValueListenable] that projects a parent state to a fine-grained
/// sub-property and only fires listeners when the selected value actually changes.
class _MappedValueListenable<S, T> extends ValueListenable<T> {
  _MappedValueListenable(this._source, this._selector) {
    _lastValue = _selector(_source.value);
    _source.addListener(_onSourceChanged);
  }

  final ValueListenable<S> _source;
  final T Function(S) _selector;
  final Set<VoidCallback> _listeners = <VoidCallback>{};
  late T _lastValue;

  void _onSourceChanged() {
    final newValue = _selector(_source.value);
    if (newValue != _lastValue) {
      _lastValue = newValue;
      for (final listener in List<VoidCallback>.from(_listeners)) {
        listener();
      }
    }
  }

  @override
  void addListener(VoidCallback listener) => _listeners.add(listener);

  @override
  void removeListener(VoidCallback listener) => _listeners.remove(listener);

  @override
  T get value => _lastValue;
}

/// Thin reactive central state store for Tona Studio (`Track MC.6`).
///
/// Holds 10 independent versioned slice [ValueNotifier]s corresponding to each
/// domain slice in `StudioSlice`. Updates slices on [StateDelta] with [SliceVersion]
/// monotonic checking, skipping stale or out-of-order slice arrivals.
class StudioStore {
  final ValueNotifier<WorkspaceSlice?> workspaceSliceNotifier;
  final ValueNotifier<ArrangementSlice?> arrangementSliceNotifier;
  final ValueNotifier<TracksMixerSlice?> tracksMixerSliceNotifier;
  final ValueNotifier<DevicesSlice?> devicesSliceNotifier;
  final ValueNotifier<PatternEditorSlice?> patternEditorSliceNotifier;
  final ValueNotifier<LiveSlice?> liveSliceNotifier;
  final ValueNotifier<TransportSlice?> transportSliceNotifier;
  final ValueNotifier<CollabSlice?> collabSliceNotifier;
  final ValueNotifier<AgentChatSlice?> agentChatSliceNotifier;
  final ValueNotifier<PreferencesSlice?> preferencesSliceNotifier;
  final ValueNotifier<String?> hydrationErrorNotifier = ValueNotifier<String?>(
    null,
  );

  String? get hydrationError => hydrationErrorNotifier.value;
  set hydrationError(String? value) {
    hydrationErrorNotifier.value = value;
  }

  final Map<Type, int> _sliceVersions = <Type, int>{};
  Rev? currentRev;

  StudioStore({
    WorkspaceSlice? initialWorkspace,
    ArrangementSlice? initialArrangement,
    TracksMixerSlice? initialTracksMixer,
    DevicesSlice? initialDevices,
    PatternEditorSlice? initialPatternEditor,
    LiveSlice? initialLive,
    TransportSlice? initialTransport,
    CollabSlice? initialCollab,
    AgentChatSlice? initialAgentChat,
    PreferencesSlice? initialPreferences,
  }) : workspaceSliceNotifier = ValueNotifier<WorkspaceSlice?>(
         initialWorkspace,
       ),
       arrangementSliceNotifier = ValueNotifier<ArrangementSlice?>(
         initialArrangement,
       ),
       tracksMixerSliceNotifier = ValueNotifier<TracksMixerSlice?>(
         initialTracksMixer,
       ),
       devicesSliceNotifier = ValueNotifier<DevicesSlice?>(initialDevices),
       patternEditorSliceNotifier = ValueNotifier<PatternEditorSlice?>(
         initialPatternEditor,
       ),
       liveSliceNotifier = ValueNotifier<LiveSlice?>(initialLive),
       transportSliceNotifier = ValueNotifier<TransportSlice?>(
         initialTransport,
       ),
       collabSliceNotifier = ValueNotifier<CollabSlice?>(initialCollab),
       agentChatSliceNotifier = ValueNotifier<AgentChatSlice?>(
         initialAgentChat,
       ),
       preferencesSliceNotifier = ValueNotifier<PreferencesSlice?>(
         initialPreferences,
       ) {
    if (initialWorkspace != null) {
      _sliceVersions[WorkspaceSlice] = initialWorkspace.sliceVersion.value;
    }
    if (initialArrangement != null) {
      _sliceVersions[ArrangementSlice] = initialArrangement.sliceVersion.value;
    }
    if (initialTracksMixer != null) {
      _sliceVersions[TracksMixerSlice] = initialTracksMixer.sliceVersion.value;
    }
    if (initialDevices != null) {
      _sliceVersions[DevicesSlice] = initialDevices.sliceVersion.value;
    }
    if (initialPatternEditor != null) {
      _sliceVersions[PatternEditorSlice] =
          initialPatternEditor.sliceVersion.value;
    }
    if (initialLive != null) {
      _sliceVersions[LiveSlice] = initialLive.sliceVersion.value;
    }
    if (initialTransport != null) {
      _sliceVersions[TransportSlice] = initialTransport.sliceVersion.value;
    }
    if (initialCollab != null) {
      _sliceVersions[CollabSlice] = initialCollab.sliceVersion.value;
    }
    if (initialAgentChat != null) {
      _sliceVersions[AgentChatSlice] = initialAgentChat.sliceVersion.value;
    }
    if (initialPreferences != null) {
      _sliceVersions[PreferencesSlice] = initialPreferences.sliceVersion.value;
    }
  }

  // Slice value getters
  WorkspaceSlice? get workspaceSlice => workspaceSliceNotifier.value;
  ArrangementSlice? get arrangementSlice => arrangementSliceNotifier.value;
  TracksMixerSlice? get tracksMixerSlice => tracksMixerSliceNotifier.value;
  MixerSlice? get mixerSlice => tracksMixerSliceNotifier.value;
  DevicesSlice? get devicesSlice => devicesSliceNotifier.value;
  PatternEditorSlice? get patternEditorSlice =>
      patternEditorSliceNotifier.value;
  EditorSlice? get editorSlice => patternEditorSliceNotifier.value;
  LiveSlice? get liveSlice => liveSliceNotifier.value;
  TransportSlice? get transportSlice => transportSliceNotifier.value;
  CollabSlice? get collabSlice => collabSliceNotifier.value;
  AgentChatSlice? get agentChatSlice => agentChatSliceNotifier.value;
  AiChatSlice? get aiChatSlice => agentChatSliceNotifier.value;
  PreferencesSlice? get preferencesSlice => preferencesSliceNotifier.value;

  // Convenient Aliases
  ValueNotifier<MixerSlice?> get mixerSliceNotifier => tracksMixerSliceNotifier;
  ValueNotifier<EditorSlice?> get editorSliceNotifier =>
      patternEditorSliceNotifier;
  ValueNotifier<AiChatSlice?> get aiChatSliceNotifier => agentChatSliceNotifier;

  /// Creates a fine-grained, memoized [ValueListenable] that projects state.
  ValueListenable<T> select<S, T>(
    ValueListenable<S> source,
    T Function(S state) selector,
  ) => _MappedValueListenable<S, T>(source, selector);

  // Fine-grained ValueListenable Selectors
  ValueListenable<String> get codeTextListenable =>
      select(workspaceSliceNotifier, (s) => s?.codeText ?? '');
  ValueListenable<String> get activeFileListenable =>
      select(workspaceSliceNotifier, (s) => s?.activeFile ?? 'main.tona');
  ValueListenable<SaveStatus?> get saveStatusListenable =>
      select(workspaceSliceNotifier, (s) => s?.saveState);

  ValueListenable<double> get bpmListenable =>
      select(transportSliceNotifier, (s) => s?.bpm ?? 128.0);
  ValueListenable<bool> get isPlayingListenable =>
      select(transportSliceNotifier, (s) => s?.isPlaying ?? false);
  ValueListenable<double> get playheadBeatListenable =>
      select(transportSliceNotifier, (s) => s?.playhead.value ?? 0.0);

  ValueListenable<List<ClipSummary>> get clipsListenable => select(
    arrangementSliceNotifier,
    (s) => s?.clips ?? const <ClipSummary>[],
  );
  ValueListenable<List<MarkerSummary>> get markersListenable => select(
    arrangementSliceNotifier,
    (s) => s?.markers ?? const <MarkerSummary>[],
  );
  ValueListenable<List<SectionSummary>> get sectionsListenable => select(
    arrangementSliceNotifier,
    (s) => s?.sections ?? const <SectionSummary>[],
  );

  ValueListenable<List<TrackMixerEntry>> get trackStripsListenable => select(
    tracksMixerSliceNotifier,
    (s) => s?.tracks ?? const <TrackMixerEntry>[],
  );

  ValueListenable<List<TrackDevicesEntry>> get trackDevicesListenable => select(
    devicesSliceNotifier,
    (s) => s?.trackDevices ?? const <TrackDevicesEntry>[],
  );

  ValueListenable<List<NoteEntry>> get notesListenable => select(
    patternEditorSliceNotifier,
    (s) => s?.notes ?? const <NoteEntry>[],
  );
  ValueListenable<List<DrumPatternEntry>> get drumPatternsListenable => select(
    patternEditorSliceNotifier,
    (s) => s?.drumPatterns ?? const <DrumPatternEntry>[],
  );

  ValueListenable<List<PeerEntry>> get peersListenable =>
      select(collabSliceNotifier, (s) => s?.peers ?? const <PeerEntry>[]);

  ValueListenable<List<AgentMessageEntry>> get agentMessagesListenable =>
      select(
        agentChatSliceNotifier,
        (s) => s?.messages ?? const <AgentMessageEntry>[],
      );

  ValueListenable<String> get themeListenable =>
      select(preferencesSliceNotifier, (s) => s?.theme ?? 'dark');

  /// Applies a [StateDelta] with monotonic [SliceVersion] checking.
  void applyDelta(StateDelta delta) {
    currentRev = delta.rev;
    for (final slice in delta.changedSlices) {
      final currentVer = _sliceVersions[slice.runtimeType];
      if (currentVer != null && slice.sliceVersion.value < currentVer) {
        // Skip stale slice update.
        continue;
      }
      _sliceVersions[slice.runtimeType] = slice.sliceVersion.value;

      switch (slice) {
        case WorkspaceSlice():
          workspaceSliceNotifier.value = slice;
        case ArrangementSlice():
          arrangementSliceNotifier.value = slice;
        case TracksMixerSlice():
          tracksMixerSliceNotifier.value = slice;
        case DevicesSlice():
          devicesSliceNotifier.value = slice;
        case PatternEditorSlice():
          patternEditorSliceNotifier.value = slice;
        case LiveSlice():
          liveSliceNotifier.value = slice;
        case TransportSlice():
          transportSliceNotifier.value = slice;
        case CollabSlice():
          collabSliceNotifier.value = slice;
        case AgentChatSlice():
          agentChatSliceNotifier.value = slice;
        case PreferencesSlice():
          preferencesSliceNotifier.value = slice;
      }
    }
  }

  /// Handles incoming [ServerEnvelope] events.
  void handleServerEnvelope(ServerEnvelope envelope) {
    switch (envelope) {
      case ServerEnvelopeStateDelta(:final delta):
        applyDelta(delta);
      case ServerEnvelopeSaveStatusChanged(:final status):
        final current = workspaceSlice;
        if (current != null) {
          workspaceSliceNotifier.value = WorkspaceSlice(
            sliceVersion: current.sliceVersion,
            codeText: current.codeText,
            activeFile: current.activeFile,
            saveState: status,
          );
        }
      default:
        break;
    }
  }

  /// Disposes all 10 slice notifiers.
  void dispose() {
    workspaceSliceNotifier.dispose();
    arrangementSliceNotifier.dispose();
    tracksMixerSliceNotifier.dispose();
    devicesSliceNotifier.dispose();
    patternEditorSliceNotifier.dispose();
    liveSliceNotifier.dispose();
    transportSliceNotifier.dispose();
    collabSliceNotifier.dispose();
    agentChatSliceNotifier.dispose();
    preferencesSliceNotifier.dispose();
    hydrationErrorNotifier.dispose();
  }
}
