part of 'keymap_models.dart';

/// Supported industry-standard DAW keymap presets (M6.4).
enum DawKeymapPreset {
  defaultPreset(
    'Default / Tona Pro',
    'High-density ergonomic keyboard clustering around QWERTY with intuitive modifier chords',
  ),
  ableton(
    'Studio Live',
    'Standard live session workflow (Tab view toggles, Alt+Cmd+B/M/C/P drawers, Ctrl/Cmd+E split)',
  ),
  bitwig(
    'Modular Grid',
    'Modular grid workflow (S split at cursor, Q quantize, R record, L loop, B browser, D detail)',
  );

  const DawKeymapPreset(this.displayName, this.description);
  final String displayName;
  final String description;

  /// Returns default chord-to-action bindings for this preset.
  Map<String, StudioShortcutAction> get bindings => defaultBindingsFor(this);

  /// Single canonical shortcut binding table across Default, Studio Live, and Modular Grid presets.
  static Map<String, StudioShortcutAction> defaultBindingsFor(
    DawKeymapPreset preset,
  ) {
    final map = <String, StudioShortcutAction>{
      'Space': StudioShortcutAction.playStop,
      'Shift+Space': StudioShortcutAction.stopAndReturn,
      'F9': StudioShortcutAction.record,
      'Meta+KeyL': StudioShortcutAction.toggleLoop,
      'KeyK': StudioShortcutAction.toggleMetronome,
      'KeyO': StudioShortcutAction.toggleMetronome,
      'Meta+Shift+KeyM': StudioShortcutAction.toggleMetronome,
      'Meta+KeyZ': StudioShortcutAction.undo,
      'Meta+Shift+KeyZ': StudioShortcutAction.redo,
      'Meta+KeyY': StudioShortcutAction.redo,
      'Meta+KeyS': StudioShortcutAction.save,
      'Alt+Shift+KeyF': StudioShortcutAction.formatScript,
      'Meta+Shift+KeyF': StudioShortcutAction.formatScript,
      'Meta+KeyE': StudioShortcutAction.splitAtPlayhead,
      'KeyC': StudioShortcutAction.splitAtPlayhead,
      'Meta+KeyD': StudioShortcutAction.duplicate,
      'Meta+KeyC': StudioShortcutAction.copy,
      'Meta+KeyX': StudioShortcutAction.cut,
      'Meta+KeyV': StudioShortcutAction.paste,
      'Delete': StudioShortcutAction.deleteSelection,
      'Backspace': StudioShortcutAction.deleteSelection,
      'Meta+KeyA': StudioShortcutAction.selectAll,
      'Meta+KeyU': StudioShortcutAction.quantize,
      'Meta+KeyJ': StudioShortcutAction.consolidate,
      'Digit0': StudioShortcutAction.muteSelection,
      'Alt+KeyM': StudioShortcutAction.muteSelection,
      'Shift+KeyS': StudioShortcutAction.soloTrack,
      'Alt+KeyS': StudioShortcutAction.soloTrack,
      'Shift+KeyM': StudioShortcutAction.muteTrack,
      'Shift+KeyC': StudioShortcutAction.armTrack,
      'Alt+KeyC': StudioShortcutAction.armTrack,
      'Meta+KeyG': StudioShortcutAction.groupTracks,
      'Meta+Shift+KeyG': StudioShortcutAction.ungroupTracks,
      'Meta+Shift+KeyD': StudioShortcutAction.duplicateTrack,
      'Alt+Meta+KeyS': StudioShortcutAction.clearAllSolos,
      'Alt+Meta+KeyU': StudioShortcutAction.unmuteAllTracks,
      'KeyM': StudioShortcutAction.toggleComputerMidiKeyboard,
      'CapsLock': StudioShortcutAction.toggleComputerMidiKeyboard,
      'Alt+KeyK': StudioShortcutAction.toggleComputerMidiKeyboard,
      'Tab': StudioShortcutAction.switchViewArrange,
      'Shift+Tab': StudioShortcutAction.switchViewPerform,
      'F12': StudioShortcutAction.switchViewMix,
      'Alt+Meta+KeyM': StudioShortcutAction.switchViewMix,
      'Meta+KeyB': StudioShortcutAction.toggleBrowser,
      'Alt+Meta+KeyB': StudioShortcutAction.toggleBrowser,
      'Alt+Meta+KeyD': StudioShortcutAction.toggleDetailTray,
      'Alt+Meta+KeyC': StudioShortcutAction.toggleCodeEditor,
      'Alt+Meta+KeyI': StudioShortcutAction.toggleInspector,
      'Alt+Meta+KeyP': StudioShortcutAction.toggleAiDrawer,
      'Meta+KeyK': StudioShortcutAction.openCommandPalette,
      'Meta+Comma': StudioShortcutAction.openPreferences,
      'Equal': StudioShortcutAction.zoomIn,
      'Shift+Equal': StudioShortcutAction.zoomIn,
      'Meta+Equal': StudioShortcutAction.zoomIn,
      'Meta+Shift+Equal': StudioShortcutAction.zoomIn,
      'Minus': StudioShortcutAction.zoomOut,
      'Meta+Minus': StudioShortcutAction.zoomOut,
      'KeyZ': StudioShortcutAction.zoomToFit,
      'Meta+Digit0': StudioShortcutAction.zoomToFit,
      'KeyF': StudioShortcutAction.followPlayhead,
      'Meta+KeyM': StudioShortcutAction.midiLearn,
      'Alt+Digit1': StudioShortcutAction.workspacePreset1,
      'Alt+Digit2': StudioShortcutAction.workspacePreset2,
      'Alt+Digit3': StudioShortcutAction.workspacePreset3,
      'Alt+Digit4': StudioShortcutAction.workspacePreset4,
      'Alt+Digit5': StudioShortcutAction.workspacePreset5,
    };

    switch (preset) {
      case DawKeymapPreset.defaultPreset:
        break;
      case DawKeymapPreset.ableton:
        map['Meta+KeyE'] = StudioShortcutAction.splitAtPlayhead;
        map['Alt+Meta+KeyM'] = StudioShortcutAction.switchViewMix;
      case DawKeymapPreset.bitwig:
        map['KeyB'] = StudioShortcutAction.splitAtPlayhead;
        map['KeyQ'] = StudioShortcutAction.quantize;
        map['Alt+KeyA'] = StudioShortcutAction.muteSelection;
        map['F2'] = StudioShortcutAction.switchViewPerform;
        map['F3'] = StudioShortcutAction.switchViewMix;
        map['KeyI'] = StudioShortcutAction.toggleInspector;
        map['Digit1'] = StudioShortcutAction.zoomToFit;
    }
    return map;
  }

  /// Maps action to default chord for [preset].
  static Map<StudioShortcutAction, String> defaultChordsFor(
    DawKeymapPreset preset,
  ) {
    final bindings = defaultBindingsFor(preset);
    final chords = <StudioShortcutAction, String>{};
    for (final entry in bindings.entries) {
      chords.putIfAbsent(entry.value, () => entry.key);
    }
    return chords;
  }
}

/// Represents a detected conflict between keyboard shortcut bindings (M6.4).
class KeymapConflict {
  const KeymapConflict({
    required this.chord,
    required this.firstAction,
    required this.secondAction,
    String? message,
  }) : _message = message;

  /// Backwards-compatible constructor for existing tests.
  KeymapConflict.legacy({
    required this.chord,
    required StudioShortcutAction existingAction,
    required StudioShortcutAction incomingAction,
  }) : firstAction = existingAction,
       secondAction = incomingAction,
       _message =
           "Shortcut chord '$chord' collides between '${existingAction.label}' and '${incomingAction.label}'";

  final String chord;
  final StudioShortcutAction firstAction;
  final StudioShortcutAction secondAction;
  final String? _message;

  String get message =>
      _message ??
      "Shortcut chord '$chord' is bound to both '${firstAction.label}' and '${secondAction.label}'";

  StudioShortcutAction get existingAction => firstAction;
  StudioShortcutAction get incomingAction => secondAction;

  @override
  String toString() => message;
}

/// Diagnostic engine detecting chord conflicts across DAW shortcuts (M6.4).
class KeymapConflictDetector {
  const KeymapConflictDetector._();

  /// Detects conflicts where multiple distinct actions are bound to the same chord.
  ///
  /// Merges [baseBindings] with [customOverrides], verifying no chords collide.
  static List<KeymapConflict> detectConflicts({
    required Map<String, StudioShortcutAction> baseBindings,
    Map<String, String>? customOverrides,
  }) {
    final actionToChord = <StudioShortcutAction, String>{};
    for (final entry in baseBindings.entries) {
      actionToChord[entry.value] = entry.key;
    }

    if (customOverrides != null) {
      for (final entry in customOverrides.entries) {
        final action = StudioShortcutAction.fromActionId(entry.key);
        if (action == null) continue;
        final trimmed = entry.value.trim();
        if (trimmed.isEmpty) {
          actionToChord.remove(action);
        } else {
          actionToChord[action] = trimmed;
        }
      }
    }

    final chordToActions = <String, List<StudioShortcutAction>>{};
    for (final entry in actionToChord.entries) {
      chordToActions
          .putIfAbsent(entry.value, () => <StudioShortcutAction>[])
          .add(entry.key);
    }

    final conflicts = <KeymapConflict>[];
    for (final entry in chordToActions.entries) {
      final chord = entry.key;
      final actions = entry.value;
      if (actions.length > 1) {
        for (var i = 0; i < actions.length; i++) {
          for (var j = i + 1; j < actions.length; j++) {
            conflicts.add(
              KeymapConflict(
                chord: chord,
                firstAction: actions[i],
                secondAction: actions[j],
              ),
            );
          }
        }
      }
    }
    return List<KeymapConflict>.unmodifiable(conflicts);
  }
}
