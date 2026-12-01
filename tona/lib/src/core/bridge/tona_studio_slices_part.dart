import '../store/studio_store.dart';

export '../store/studio_store.dart';

/// Legacy alias and wrapper for [StudioStore].
class TonaStudioSliceNotifiers extends StudioStore {
  TonaStudioSliceNotifiers({
    super.initialWorkspace,
    super.initialArrangement,
    super.initialTracksMixer,
    super.initialDevices,
    super.initialPatternEditor,
    super.initialLive,
    super.initialTransport,
    super.initialCollab,
    super.initialAgentChat,
    super.initialPreferences,
  });
}

/// Type alias for [TonaStudioSliceNotifiers].
typedef TonaStudioSlices = TonaStudioSliceNotifiers;
