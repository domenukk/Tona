import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'keymap_controller.dart' as input;
import 'keymap_models.dart';

export 'keymap_models.dart';

/// Standard DAW keymap profile presets (`M6.4`).
enum KeymapProfile {
  defaultProfile('Default', 'Tona Pro modern ergonomic standard key bindings'),
  ableton(
    'Studio Live',
    'Session and arrangement workflow shortcuts and tool chords',
  ),
  bitwig(
    'Modular Grid',
    'Modular grid workflow shortcuts and inspector toggles',
  ),
  logicPro11(
    'Linear Composer',
    'Composer timeline shortcuts (X mixer, E editor, Mod+R duplicate)',
  ),
  flStudio24(
    'Pattern Studio',
    'Step and pattern shortcuts (F5 playlist, F7 piano roll, F9 mixer)',
  );

  const KeymapProfile(this.displayName, this.description);
  final String displayName;
  final String description;

  /// Canonical alias for [KeymapProfile.defaultProfile].
  static const KeymapProfile tonaPro = KeymapProfile.defaultProfile;

  input.KeymapProfilePreset get toPreset => switch (this) {
    KeymapProfile.defaultProfile => input.KeymapProfilePreset.tonaPro,
    KeymapProfile.ableton => input.KeymapProfilePreset.abletonLive12,
    KeymapProfile.bitwig => input.KeymapProfilePreset.bitwigStudio5,
    KeymapProfile.logicPro11 => input.KeymapProfilePreset.logicPro11,
    KeymapProfile.flStudio24 => input.KeymapProfilePreset.flStudio24,
  };

  static KeymapProfile fromPreset(input.KeymapProfilePreset preset) =>
      switch (preset) {
        input.KeymapProfilePreset.tonaPro => KeymapProfile.defaultProfile,
        input.KeymapProfilePreset.abletonLive12 => KeymapProfile.ableton,
        input.KeymapProfilePreset.bitwigStudio5 => KeymapProfile.bitwig,
        input.KeymapProfilePreset.logicPro11 => KeymapProfile.logicPro11,
        input.KeymapProfilePreset.flStudio24 => KeymapProfile.flStudio24,
        input.KeymapProfilePreset.proTools => KeymapProfile.defaultProfile,
      };

  static KeymapProfile fromName(String name) {
    final resolvedPreset = input.KeymapProfilePreset.tryFromName(name);
    if (resolvedPreset != null) {
      return fromPreset(resolvedPreset);
    }
    final lower = name.trim().toLowerCase();
    for (final profile in KeymapProfile.values) {
      if (profile.name.toLowerCase() == lower ||
          profile.displayName.toLowerCase() == lower ||
          lower.contains(profile.name.toLowerCase())) {
        return profile;
      }
    }
    return KeymapProfile.defaultProfile;
  }
}

/// Zero-state delegating facade over the canonical [input.KeymapController] (`M6.4` / `M41.3`).
class KeymapController extends ChangeNotifier {
  KeymapController({
    KeymapProfile initialProfile = KeymapProfile.defaultProfile,
    input.KeymapProfilePreset? initialPreset,
    Map<String, StudioShortcutAction>? customOverrides,
    input.KeymapController? engine,
  }) : _activeProfile =
           initialPreset != null
               ? KeymapProfile.fromPreset(initialPreset)
               : initialProfile,
       _ownsEngine = engine == null,
       _engine =
           engine ??
           input.KeymapController(
             initialProfile: initialPreset ?? initialProfile.toPreset,
             customOverrides: customOverrides,
           ) {
    if (engine != null) {
      _engine.setProfile(
        initialPreset ?? initialProfile.toPreset,
        notify: false,
      );
      if (customOverrides != null) {
        for (final entry in customOverrides.entries) {
          _engine.bindShortcut(
            entry.key,
            entry.value,
            force: true,
            notify: false,
          );
        }
      }
    }
    _engine.addListener(notifyListeners);
  }

  KeymapProfile _activeProfile;
  final bool _ownsEngine;
  final input.KeymapController _engine;

  input.KeymapController get engine => _engine;
  input.KeymapProfilePreset get activePreset => _engine.activeProfile;
  KeymapProfile get activeProfile => switch (_engine.activeProfile) {
    input.KeymapProfilePreset.tonaPro => KeymapProfile.defaultProfile,
    input.KeymapProfilePreset.abletonLive12 => KeymapProfile.ableton,
    input.KeymapProfilePreset.bitwigStudio5 => KeymapProfile.bitwig,
    input.KeymapProfilePreset.logicPro11 => KeymapProfile.logicPro11,
    input.KeymapProfilePreset.flStudio24 => KeymapProfile.flStudio24,
    input.KeymapProfilePreset.proTools => _activeProfile,
  };
  Map<String, StudioShortcutAction> get bindings => _engine.bindings;
  Map<String, String> get customActionBindings => _engine.customActionBindings;
  List<KeymapConflict> get conflicts => _engine.conflicts;
  Map<StudioShortcutAction, String> get actionToBinding =>
      _engine.actionToBinding;

  void setProfile(KeymapProfile profile) {
    _activeProfile = profile;
    _engine.setProfile(profile.toPreset);
  }

  void setPreset(input.KeymapProfilePreset preset, {bool notify = true}) {
    _activeProfile = KeymapProfile.fromPreset(preset);
    _engine.setProfile(preset, notify: notify);
  }

  KeymapConflict? detectShortcutConflict(
    String chord,
    StudioShortcutAction action,
  ) => _engine.detectShortcutConflict(chord, action);

  bool hasConflict(String chord, StudioShortcutAction action) =>
      _engine.hasConflict(chord, action);

  List<KeymapConflict> detectAllConflicts([
    Map<String, StudioShortcutAction>? candidateBindings,
  ]) => _engine.detectAllConflicts(candidateBindings);

  KeymapConflict? bindShortcut(
    String chord,
    StudioShortcutAction action, {
    bool force = true,
    bool notify = true,
  }) => _engine.bindShortcut(chord, action, force: force, notify: notify);

  void unbindShortcut(String chord) => _engine.unbindShortcut(chord);

  void unbindAction(StudioShortcutAction action, {bool notify = true}) =>
      _engine.unbindAction(action, notify: notify);

  void resetActionToDefault(
    StudioShortcutAction action, {
    bool notify = true,
  }) => _engine.resetActionToDefault(action, notify: notify);

  void clearCustomBindings({bool notify = true}) =>
      _engine.clearCustomBindings(notify: notify);

  void replaceCustomBindings(
    Map<String, String> overrides, {
    bool notify = true,
  }) => _engine.replaceCustomBindings(overrides, notify: notify);

  void resetToProfile(KeymapProfile profile) {
    _activeProfile = profile;
    _engine.clearCustomBindings(notify: false);
    _engine.setProfile(profile.toPreset);
  }

  StudioShortcutAction? resolveShortcut(
    String chord, {
    bool isTextInputFocused = false,
  }) => _engine.resolveShortcutAction(
    chord,
    isTextInputFocused: isTextInputFocused,
  );

  StudioShortcutAction? resolvePresetShortcut(
    String chord, {
    bool isTextInputFocused = false,
  }) => _engine.resolvePresetShortcut(
    chord,
    isTextInputFocused: isTextInputFocused,
  );

  static String normalizeChord(String raw) =>
      input.KeymapController.normalizeChord(raw);

  static String? chordFromKeyEvent(KeyEvent event) =>
      input.KeymapController.chordFromKeyEvent(event);

  static String formatDisplayChord(String chord, {TargetPlatform? platform}) =>
      input.KeymapController.formatDisplayChord(chord, platform: platform);

  @override
  void dispose() {
    _engine.removeListener(notifyListeners);
    if (_ownsEngine) {
      _engine.dispose();
    }
    super.dispose();
  }
}
