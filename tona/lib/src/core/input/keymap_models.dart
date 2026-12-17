part 'keymap_defaults_part.dart';

/// Ergonomic categories grouping DAW shortcut actions (`M6.4`).
enum ActionCategory {
  transport('Transport'),
  edit('Editing'),
  view('View & Panels'),
  track('Track & Mixer'),
  zoom('Zoom & Navigation'),
  system('System & Settings');

  const ActionCategory(this.displayName);
  final String displayName;
}

/// Backwards-compatible alias for [ActionCategory].
typedef StudioShortcutCategory = ActionCategory;

/// Text input focus behavior policy for shortcut activation (`M6.4`).
enum ActionFocusPolicy { yieldToTextInput, global }

/// Sealed action supertype shared by [StudioShortcutAction] and [StudioAction] (`M28.2`).
sealed class KeymapBindableAction {
  String get actionId;
  String get label;
}

/// Canonical DAW actions dispatchable by keyboard shortcuts or MIDI bindings.
enum StudioAction implements KeymapBindableAction {
  togglePlayPause('transport.play_pause', 'Play / Pause Transport'),
  continueAtCursor(
    'transport.continue_at_cursor',
    'Continue Playback at Cursor',
  ),
  toggleGlobalRecord('transport.record_arm_global', 'Toggle Global Recording'),
  captureRetroactiveMidi(
    'transport.capture_retro_midi',
    'Capture Retroactive MIDI (5-min buffer)',
  ),
  toggleLoop('transport.loop_toggle', 'Toggle Loop Region'),
  switchArrangeSession(
    'view.switch_arrange_session',
    'Switch Arrangement / Session View',
  ),
  switchClipDevice(
    'view.switch_clip_device',
    'Switch Clip Editor / Device Rack Focus',
  ),
  toggleDualStackedDetail(
    'view.toggle_dual_stacked_detail',
    'Toggle Dual-Stacked Detail View',
  ),
  toggleInPlaceMixer(
    'view.toggle_in_place_mixer',
    'Toggle In-Place Arrangement Mixer',
  ),
  toggleBrowser('view.toggle_browser', 'Toggle Left Browser'),
  toggleCodeDrawer(
    'view.toggle_code_drawer',
    'Toggle Multi-File Tona Code Drawer',
  ),
  toggleInspector('view.toggle_inspector', 'Toggle Context Inspector'),
  toggleCoProducerAi(
    'view.toggle_coproducer_ai',
    'Toggle AI Co-Producer & Collab Drawer',
  ),
  popOutFloatingWindow(
    'view.pop_out_floating_window',
    'Pop Out Floating Multi-Monitor Window',
  ),
  toggleAutomationLanes(
    'view.toggle_automation_lanes',
    'Toggle Foldable Bézier Automation Lanes',
  ),
  toolPointerSelect('tool.pointer_select', 'Select Pointer Tool'),
  toolPencilDraw('tool.pencil_draw', 'Select Pencil Draw Tool'),
  toolRazorSplit('tool.razor_split', 'Select Razor Split Tool'),
  toolSlipContent('tool.slip_content', 'Select Slip Content Tool'),
  toolWarpMarker('tool.warp_marker', 'Select Warp Marker Tool'),
  duplicateSelection('edit.duplicate_selection', 'Duplicate Selection'),
  consolidateToVstem(
    'edit.consolidate_to_vstem',
    'Consolidate to 24-bit Audio Stem',
  ),
  quantizeToGrid('edit.quantize_to_grid', 'Quantize to Active Grid/Groove'),
  reverseSampleClip('edit.reverse_sample_clip', 'Reverse Selected Audio Clip'),
  narrowGrid('grid.narrow_subdivision', 'Narrow Grid Subdivision'),
  widenGrid('grid.widen_subdivision', 'Widen Grid Subdivision'),
  toggleTripletGrid('grid.toggle_triplet', 'Toggle Triplet Grid'),
  toggleMagneticSnap(
    'grid.toggle_magnetic_snap',
    'Toggle Magnetic Grid Snapping',
  ),
  toggleMidiLearn(
    'midi.toggle_midi_learn',
    'Toggle Hardware MIDI Learn Overlay',
  ),
  toggleComputerMidiKeyboard(
    'midi.toggle_computer_keyboard',
    'Toggle Computer MIDI Keyboard',
  );

  const StudioAction(this.actionId, this.label);
  @override
  final String actionId;
  @override
  final String label;
}

const StudioShortcutAction _kToggleComputerMidiKeyboardAction =
    StudioShortcutAction._(
      32,
      'toggleComputerMidiKeyboard',
      'midi.toggle_computer_keyboard',
      'Toggle Computer MIDI Keyboard',
      ActionCategory.system,
    );

/// Typed canonical DAW shortcut actions (`M6.4`, `M41.3`).
final class StudioShortcutAction implements KeymapBindableAction {
  const StudioShortcutAction._(
    this.index,
    this.name,
    this.actionId,
    this.label,
    this.category, [
    this.textFocusPolicy = ActionFocusPolicy.yieldToTextInput,
    this.zoomPixelsPerBeat = 0.0,
  ]);

  final int index;
  final String name;
  @override
  final String actionId;
  @override
  final String label;
  final ActionCategory category;
  final ActionFocusPolicy textFocusPolicy;
  final double zoomPixelsPerBeat;

  // Transport
  static const StudioShortcutAction playStop = StudioShortcutAction._(
    0,
    'playStop',
    'transport.play_stop',
    'Play / Stop Transport',
    ActionCategory.transport,
  );
  static const StudioShortcutAction stopAndReturn = StudioShortcutAction._(
    1,
    'stopAndReturn',
    'transport.stop_and_return',
    'Stop & Return to Zero',
    ActionCategory.transport,
  );
  static const StudioShortcutAction record = StudioShortcutAction._(
    2,
    'record',
    'transport.record',
    'Toggle Global Record',
    ActionCategory.transport,
  );
  static const StudioShortcutAction toggleLoop = StudioShortcutAction._(
    3,
    'toggleLoop',
    'transport.toggle_loop',
    'Toggle Loop Region',
    ActionCategory.transport,
  );
  static const StudioShortcutAction toggleMetronome = StudioShortcutAction._(
    4,
    'toggleMetronome',
    'transport.toggle_metronome',
    'Toggle Metronome Click',
    ActionCategory.transport,
  );

  // Edit
  static const StudioShortcutAction undo = StudioShortcutAction._(
    5,
    'undo',
    'edit.undo',
    'Undo Last Action',
    ActionCategory.edit,
  );
  static const StudioShortcutAction redo = StudioShortcutAction._(
    6,
    'redo',
    'edit.redo',
    'Redo Last Action',
    ActionCategory.edit,
  );
  static const StudioShortcutAction save = StudioShortcutAction._(
    7,
    'save',
    'edit.save',
    'Save Project Snapshot',
    ActionCategory.edit,
    ActionFocusPolicy.global,
  );
  static const StudioShortcutAction formatScript = StudioShortcutAction._(
    42,
    'formatScript',
    'edit.format_script',
    'Format Script',
    ActionCategory.edit,
    ActionFocusPolicy.global,
  );
  static const StudioShortcutAction splitAtPlayhead = StudioShortcutAction._(
    8,
    'splitAtPlayhead',
    'edit.split_at_playhead',
    'Split Clip at Playhead',
    ActionCategory.edit,
  );
  static const StudioShortcutAction duplicate = StudioShortcutAction._(
    9,
    'duplicate',
    'edit.duplicate',
    'Duplicate Selection',
    ActionCategory.edit,
  );
  static const StudioShortcutAction copy = StudioShortcutAction._(
    10,
    'copy',
    'edit.copy',
    'Copy Selection',
    ActionCategory.edit,
  );
  static const StudioShortcutAction cut = StudioShortcutAction._(
    11,
    'cut',
    'edit.cut',
    'Cut Selection',
    ActionCategory.edit,
  );
  static const StudioShortcutAction paste = StudioShortcutAction._(
    12,
    'paste',
    'edit.paste',
    'Paste Clipboard',
    ActionCategory.edit,
  );
  static const StudioShortcutAction deleteSelection = StudioShortcutAction._(
    13,
    'deleteSelection',
    'edit.delete_selection',
    'Delete Selection',
    ActionCategory.edit,
  );
  static const StudioShortcutAction selectAll = StudioShortcutAction._(
    14,
    'selectAll',
    'edit.select_all',
    'Select All',
    ActionCategory.edit,
  );
  static const StudioShortcutAction quantize = StudioShortcutAction._(
    15,
    'quantize',
    'edit.quantize',
    'Quantize to Grid',
    ActionCategory.edit,
  );
  static const StudioShortcutAction consolidate = StudioShortcutAction._(
    16,
    'consolidate',
    'edit.consolidate',
    'Consolidate to Audio Stem',
    ActionCategory.edit,
  );

  // Track & Mixer
  static const StudioShortcutAction muteSelection = StudioShortcutAction._(
    17,
    'muteSelection',
    'track.mute_selection',
    'Mute Selection',
    ActionCategory.track,
  );
  static const StudioShortcutAction soloTrack = StudioShortcutAction._(
    18,
    'soloTrack',
    'track.solo_track',
    'Solo Active Track',
    ActionCategory.track,
  );
  static const StudioShortcutAction muteTrack = StudioShortcutAction._(
    19,
    'muteTrack',
    'track.mute_track',
    'Mute Active Track',
    ActionCategory.track,
  );
  static const StudioShortcutAction armTrack = StudioShortcutAction._(
    20,
    'armTrack',
    'track.arm_track',
    'Arm Track for Recording',
    ActionCategory.track,
  );
  static const StudioShortcutAction groupTracks = StudioShortcutAction._(
    43,
    'groupTracks',
    'track.group_tracks',
    'Group Selected Tracks',
    ActionCategory.track,
  );
  static const StudioShortcutAction ungroupTracks = StudioShortcutAction._(
    44,
    'ungroupTracks',
    'track.ungroup_tracks',
    'Ungroup Folder Bus',
    ActionCategory.track,
  );
  static const StudioShortcutAction duplicateTrack = StudioShortcutAction._(
    45,
    'duplicateTrack',
    'track.duplicate_track',
    'Duplicate Active Track',
    ActionCategory.track,
  );
  static const StudioShortcutAction clearAllSolos = StudioShortcutAction._(
    46,
    'clearAllSolos',
    'track.clear_all_solos',
    'Clear All Solos',
    ActionCategory.track,
  );
  static const StudioShortcutAction unmuteAllTracks = StudioShortcutAction._(
    47,
    'unmuteAllTracks',
    'track.unmute_all_tracks',
    'Unmute All Tracks',
    ActionCategory.track,
  );

  // View & Navigation
  static const StudioShortcutAction switchViewArrange = StudioShortcutAction._(
    21,
    'switchViewArrange',
    'view.switch_arrange',
    'Switch to Arrangement View',
    ActionCategory.view,
  );
  static const StudioShortcutAction switchViewPerform = StudioShortcutAction._(
    22,
    'switchViewPerform',
    'view.switch_perform',
    'Switch to Performance View',
    ActionCategory.view,
  );
  static const StudioShortcutAction switchViewMix = StudioShortcutAction._(
    23,
    'switchViewMix',
    'view.switch_mix',
    'Toggle Mixer View',
    ActionCategory.view,
  );
  static const StudioShortcutAction toggleBrowser = StudioShortcutAction._(
    24,
    'toggleBrowser',
    'view.toggle_browser',
    'Toggle Left Browser',
    ActionCategory.view,
    ActionFocusPolicy.global,
  );
  static const StudioShortcutAction toggleDetailTray = StudioShortcutAction._(
    25,
    'toggleDetailTray',
    'view.toggle_detail_tray',
    'Toggle Detail Tray',
    ActionCategory.view,
    ActionFocusPolicy.global,
  );
  static const StudioShortcutAction toggleCodeEditor = StudioShortcutAction._(
    26,
    'toggleCodeEditor',
    'view.toggle_code_editor',
    'Toggle Tona Code Editor',
    ActionCategory.view,
    ActionFocusPolicy.global,
  );
  static const StudioShortcutAction toggleInspector = StudioShortcutAction._(
    27,
    'toggleInspector',
    'view.toggle_inspector',
    'Toggle Inspector Panel',
    ActionCategory.view,
    ActionFocusPolicy.global,
  );
  static const StudioShortcutAction toggleAiDrawer = StudioShortcutAction._(
    28,
    'toggleAiDrawer',
    'view.toggle_ai_drawer',
    'Toggle AI Co-Producer Drawer',
    ActionCategory.view,
    ActionFocusPolicy.global,
  );

  // System & Settings
  static const StudioShortcutAction openCommandPalette = StudioShortcutAction._(
    29,
    'openCommandPalette',
    'system.open_command_palette',
    'Open Command Palette',
    ActionCategory.system,
    ActionFocusPolicy.global,
  );
  static const StudioShortcutAction openPreferences = StudioShortcutAction._(
    30,
    'openPreferences',
    'system.open_preferences',
    'Open Preferences Modal',
    ActionCategory.system,
    ActionFocusPolicy.global,
  );
  static const StudioShortcutAction midiLearn = StudioShortcutAction._(
    31,
    'midiLearn',
    'system.midi_learn',
    'Toggle Hardware MIDI Learn Mode',
    ActionCategory.system,
    ActionFocusPolicy.global,
  );
  static StudioShortcutAction get toggleComputerMidiKeyboard =>
      _kToggleComputerMidiKeyboardAction;

  // Zoom & Timeline Navigation
  static const StudioShortcutAction zoomIn = StudioShortcutAction._(
    33,
    'zoomIn',
    'zoom.zoom_in',
    'Zoom In Timeline',
    ActionCategory.zoom,
  );
  static const StudioShortcutAction zoomOut = StudioShortcutAction._(
    34,
    'zoomOut',
    'zoom.zoom_out',
    'Zoom Out Timeline',
    ActionCategory.zoom,
  );
  static const StudioShortcutAction zoomToFit = StudioShortcutAction._(
    35,
    'zoomToFit',
    'zoom.zoom_to_fit',
    'Zoom to Fit Timeline',
    ActionCategory.zoom,
  );
  static const StudioShortcutAction followPlayhead = StudioShortcutAction._(
    36,
    'followPlayhead',
    'zoom.follow_playhead',
    'Toggle Follow Playhead',
    ActionCategory.zoom,
  );

  // Workspace Zoom Presets
  static const StudioShortcutAction workspacePreset1 = StudioShortcutAction._(
    37,
    'workspacePreset1',
    'view.workspace_preset_1',
    'Workspace Zoom Preset 1 (32 px/beat)',
    ActionCategory.zoom,
    ActionFocusPolicy.yieldToTextInput,
    32.0,
  );
  static const StudioShortcutAction workspacePreset2 = StudioShortcutAction._(
    38,
    'workspacePreset2',
    'view.workspace_preset_2',
    'Workspace Zoom Preset 2 (64 px/beat)',
    ActionCategory.zoom,
    ActionFocusPolicy.yieldToTextInput,
    64.0,
  );
  static const StudioShortcutAction workspacePreset3 = StudioShortcutAction._(
    39,
    'workspacePreset3',
    'view.workspace_preset_3',
    'Workspace Zoom Preset 3 (128 px/beat)',
    ActionCategory.zoom,
    ActionFocusPolicy.yieldToTextInput,
    128.0,
  );
  static const StudioShortcutAction workspacePreset4 = StudioShortcutAction._(
    40,
    'workspacePreset4',
    'view.workspace_preset_4',
    'Workspace Zoom Preset 4 (256 px/beat)',
    ActionCategory.zoom,
    ActionFocusPolicy.yieldToTextInput,
    256.0,
  );
  static const StudioShortcutAction workspacePreset5 = StudioShortcutAction._(
    41,
    'workspacePreset5',
    'view.workspace_preset_5',
    'Workspace Zoom Preset 5 (512 px/beat)',
    ActionCategory.zoom,
    ActionFocusPolicy.yieldToTextInput,
    512.0,
  );

  static const List<StudioShortcutAction> values = <StudioShortcutAction>[
    playStop,
    stopAndReturn,
    record,
    toggleLoop,
    toggleMetronome,
    undo,
    redo,
    save,
    formatScript,
    splitAtPlayhead,
    duplicate,
    copy,
    cut,
    paste,
    deleteSelection,
    selectAll,
    quantize,
    consolidate,
    muteSelection,
    soloTrack,
    muteTrack,
    armTrack,
    groupTracks,
    ungroupTracks,
    duplicateTrack,
    clearAllSolos,
    unmuteAllTracks,
    switchViewArrange,
    switchViewPerform,
    switchViewMix,
    toggleBrowser,
    toggleDetailTray,
    toggleCodeEditor,
    toggleInspector,
    toggleAiDrawer,
    openCommandPalette,
    openPreferences,
    midiLearn,
    _kToggleComputerMidiKeyboardAction,
    zoomIn,
    zoomOut,
    zoomToFit,
    followPlayhead,
    workspacePreset1,
    workspacePreset2,
    workspacePreset3,
    workspacePreset4,
    workspacePreset5,
  ];

  /// Canonical alias for [StudioShortcutAction.deleteSelection] (`M12.3`).
  static const StudioShortcutAction delete =
      StudioShortcutAction.deleteSelection;

  /// Resolves an action identifier or name to a typed [StudioShortcutAction].
  static StudioShortcutAction? fromActionId(String id) {
    final trimmed = id.trim();
    final normalized = trimmed
        .toLowerCase()
        .replaceAll('_', '')
        .replaceAll('.', '');
    if (normalized == 'editdelete' || normalized == 'delete') {
      return StudioShortcutAction.deleteSelection;
    }
    for (final action in values) {
      if (action.actionId == trimmed || action.name == trimmed) {
        return action;
      }
      final normActionId = action.actionId
          .toLowerCase()
          .replaceAll('_', '')
          .replaceAll('.', '');
      final normName = action.name.toLowerCase();
      if (normActionId == normalized || normName == normalized) {
        return action;
      }
    }
    return null;
  }

  @override
  String toString() => 'StudioShortcutAction.$name';
}
