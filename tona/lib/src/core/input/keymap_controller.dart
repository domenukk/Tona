import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../models/studio_preferences_models.dart' show TextFocusPolicy;
import 'keymap_models.dart';

export 'keymap_models.dart';
export 'viewport_zoom_controller.dart';

/// Standard DAW keymap preset profiles.
enum KeymapProfilePreset {
  tonaPro(
    'Tona Pro',
    'High-density ergonomic clustering around QWERTY and modifier chords',
  ),
  abletonLive12(
    'Studio Live',
    'Tab / Shift+Tab view toggles, Alt+Mod+B/M/C/P drawers, C razor',
  ),
  bitwigStudio5(
    'Modular Grid',
    'Modular inspector toggles, D/B/E tools, Q quantize, S split',
  ),
  logicPro11(
    'Linear Composer',
    'X mixer, E editor, Mod+R duplicate, R record, C cycle loop',
  ),
  flStudio24(
    'Pattern Studio',
    'F5 Playlist, F6 Step Seq, F7 Piano Roll, F9 Mixer, Mod+Q quantize',
  ),
  proTools(
    'Broadcast Post',
    '1..5 zoom memory presets, G/H horizontal zoom, B separate',
  );

  const KeymapProfilePreset(this.displayName, this.description);
  final String displayName;
  final String description;

  /// Canonical short aliases for DAW workflow keymap presets.
  static const KeymapProfilePreset ableton = KeymapProfilePreset.abletonLive12;
  static const KeymapProfilePreset bitwig = KeymapProfilePreset.bitwigStudio5;

  /// Maps to corresponding base [DawKeymapPreset].
  DawKeymapPreset get toDawPreset {
    switch (this) {
      case KeymapProfilePreset.tonaPro:
        return DawKeymapPreset.defaultPreset;
      case KeymapProfilePreset.bitwigStudio5:
        return DawKeymapPreset.bitwig;
      case KeymapProfilePreset.abletonLive12:
      case KeymapProfilePreset.logicPro11:
      case KeymapProfilePreset.flStudio24:
      case KeymapProfilePreset.proTools:
        return DawKeymapPreset.ableton;
    }
  }

  static KeymapProfilePreset? tryFromName(String name) {
    final normalized = name.trim().toLowerCase();
    if (normalized.isEmpty) return null;
    final compact = normalized
        .replaceAll(' ', '')
        .replaceAll('_', '')
        .replaceAll('-', '');
    if (compact == 'default' ||
        compact == 'defaultprofile' ||
        compact == 'tona' ||
        compact == 'tonapro') {
      return KeymapProfilePreset.tonaPro;
    }
    if (compact == 'studiolive' ||
        compact == 'studiolivematch' ||
        compact == 'ableton' ||
        compact == 'abletonlive' ||
        compact == 'abletonlive12' ||
        compact == 'abletonlive12match') {
      return KeymapProfilePreset.abletonLive12;
    }
    if (compact == 'modulargrid' ||
        compact == 'modulargridmatch' ||
        compact == 'bitwig' ||
        compact == 'bitwigstudio' ||
        compact == 'bitwigstudio5' ||
        compact == 'bitwigstudio5match') {
      return KeymapProfilePreset.bitwigStudio5;
    }
    if (compact == 'linearcomposer' ||
        compact == 'linearcomposermatch' ||
        compact == 'logic' ||
        compact == 'logicpro' ||
        compact == 'logicpro11' ||
        compact == 'logicpro11match') {
      return KeymapProfilePreset.logicPro11;
    }
    if (compact == 'patternstudio' ||
        compact == 'patternstudiomatch' ||
        compact == 'fl' ||
        compact == 'flstudio' ||
        compact == 'flstudio24' ||
        compact == 'flstudio24match') {
      return KeymapProfilePreset.flStudio24;
    }
    if (compact == 'broadcastpost' ||
        compact == 'broadcastpostmatch' ||
        compact == 'protools' ||
        compact == 'protoolsmatch') {
      return KeymapProfilePreset.proTools;
    }
    for (final p in KeymapProfilePreset.values) {
      final pName = p.name.toLowerCase();
      final pDisp = p.displayName.toLowerCase();
      if (pName == normalized ||
          pDisp == normalized ||
          pDisp.contains(normalized) ||
          normalized.contains(pName)) {
        return p;
      }
    }
    return null;
  }

  /// Migrates legacy serialized keymap names to canonical brand-free display labels,
  /// preserving `'Default'`, `'Tona Pro'`, and custom user profile identifiers.
  static String migrateSavedProfileLabel(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return abletonLive12.displayName;
    if (trimmed == 'Default' || trimmed == tonaPro.displayName) {
      return trimmed;
    }
    final resolved = tryFromName(trimmed);
    return resolved?.displayName ?? trimmed;
  }

  static KeymapProfilePreset fromName(String name) =>
      tryFromName(name) ?? KeymapProfilePreset.abletonLive12;
}

/// Backwards-compatible aliases for [KeymapProfilePreset] and [KeymapController].
typedef KeymapProfile = KeymapProfilePreset;
typedef StudioKeymapController = KeymapController;

/// Configurable Keymap Profile Engine with DAW shortcut actions and conflict detection (M6.4).
class KeymapController extends ChangeNotifier {
  KeymapController({
    KeymapProfilePreset initialProfile = KeymapProfilePreset.abletonLive12,
    Map<String, StudioShortcutAction>? customOverrides,
  }) : _activeProfile = initialProfile {
    _loadProfileBindings(initialProfile);
    if (customOverrides != null) {
      for (final entry in customOverrides.entries) {
        bindShortcut(entry.key, entry.value, force: true, notify: false);
      }
    }
  }

  KeymapProfilePreset _activeProfile;
  final Map<String, StudioAction> _chordToAction = <String, StudioAction>{};
  final Map<String, StudioShortcutAction> _chordToShortcutAction =
      <String, StudioShortcutAction>{};
  final Map<String, String> _customActionBindings = <String, String>{};
  final List<KeymapConflict> _activeConflicts = <KeymapConflict>[];

  KeymapProfilePreset get activeProfile => _activeProfile;
  Map<String, StudioAction> get chordToAction =>
      Map<String, StudioAction>.unmodifiable(_chordToAction);
  Map<String, StudioShortcutAction> get chordToShortcutAction =>
      Map<String, StudioShortcutAction>.unmodifiable(_chordToShortcutAction);
  Map<String, StudioShortcutAction> get bindings => chordToShortcutAction;
  Map<String, String> get customActionBindings =>
      Map<String, String>.unmodifiable(_customActionBindings);
  List<KeymapConflict> get conflicts =>
      List<KeymapConflict>.unmodifiable(_activeConflicts);

  /// Map from action to primary canonical chord string.
  Map<StudioShortcutAction, String> get actionToBinding {
    final map = <StudioShortcutAction, String>{};
    for (final entry in _chordToShortcutAction.entries) {
      map.putIfAbsent(entry.value, () => entry.key);
    }
    for (final entry in _customActionBindings.entries) {
      final action = _resolveShortcutActionId(entry.key);
      if (action == null) continue;
      if (entry.value.isEmpty) {
        map.remove(action);
      } else {
        map[action] = entry.value;
      }
    }
    return map;
  }

  static bool _isAsciiLetter(int cu) =>
      (cu >= 0x41 && cu <= 0x5A) || (cu >= 0x61 && cu <= 0x7A);

  static bool _isAsciiDigit(int cu) => cu >= 0x30 && cu <= 0x39;

  static String _normalizeKeyToken(String rawToken) {
    final tok = rawToken.trim();
    if (tok.isEmpty) return '';
    if (tok.length == 1) {
      final cu = tok.codeUnitAt(0);
      if (_isAsciiLetter(cu)) return 'Key${tok.toUpperCase()}';
      if (_isAsciiDigit(cu)) return 'Digit$tok';
      return switch (tok) {
        '=' || '+' => 'Equal',
        '-' => 'Minus',
        ',' => 'Comma',
        '.' => 'Period',
        '/' => 'Slash',
        '[' => 'BracketLeft',
        ']' => 'BracketRight',
        ';' => 'Semicolon',
        "'" => 'Quote',
        '`' => 'Backquote',
        '\\' => 'Backslash',
        _ => tok,
      };
    }
    final lower = tok.toLowerCase();
    if (lower.length == 4 &&
        lower.startsWith('key') &&
        _isAsciiLetter(lower.codeUnitAt(3))) {
      return 'Key${tok.substring(3).toUpperCase()}';
    }
    if (lower.length == 6 &&
        lower.startsWith('digit') &&
        _isAsciiDigit(lower.codeUnitAt(5))) {
      return 'Digit${tok.substring(5)}';
    }
    if ((lower.length == 2 || lower.length == 3) &&
        lower.codeUnitAt(0) == 0x66) {
      final fnNum = int.tryParse(lower.substring(1));
      if (fnNum != null && fnNum >= 1 && fnNum <= 24) {
        return 'F$fnNum';
      }
    }
    return switch (lower) {
      'space' || 'spacebar' => 'Space',
      'tab' => 'Tab',
      'enter' || 'return' || 'keyenter' || 'numpadenter' => 'Enter',
      'escape' || 'esc' => 'Escape',
      'backspace' => 'Backspace',
      'delete' || 'del' => 'Delete',
      'equal' || 'equals' || 'plus' || 'keyplus' || 'numpadadd' => 'Equal',
      'minus' || 'hyphen' || 'numpadsubtract' => 'Minus',
      'comma' => 'Comma',
      'period' => 'Period',
      'slash' => 'Slash',
      'bracketleft' => 'BracketLeft',
      'bracketright' => 'BracketRight',
      'semicolon' => 'Semicolon',
      'quote' => 'Quote',
      'backquote' => 'Backquote',
      'backslash' => 'Backslash',
      'arrowup' || 'up' => 'ArrowUp',
      'arrowdown' || 'down' => 'ArrowDown',
      'arrowleft' || 'left' => 'ArrowLeft',
      'arrowright' || 'right' => 'ArrowRight',
      'home' => 'Home',
      'end' => 'End',
      'pageup' => 'PageUp',
      'pagedown' => 'PageDown',
      'insert' => 'Insert',
      'capslock' => 'CapsLock',
      _ => tok,
    };
  }

  /// Canonicalizes chord strings so `'Cmd+E'`, `'Ctrl+E'`, `'Control+e'`, and `'Meta+KeyE'`
  /// all normalize to `'Meta+KeyE'`, letters map to `KeyA..KeyZ`, digits map to `Digit0..Digit9`,
  /// and modifiers sort deterministically as `Alt+Meta+Shift+<Key>`.
  static String normalizeChord(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return '';
    if (trimmed == '+') return 'Equal';

    var hasAlt = false;
    var hasMeta = false;
    var hasShift = false;
    String? mainKey;

    var start = 0;
    while (start <= trimmed.length) {
      final plusIdx = trimmed.indexOf('+', start);
      final String segment;
      if (plusIdx == -1) {
        segment = trimmed.substring(start).trim();
        start = trimmed.length + 1;
      } else if (plusIdx == start &&
          start > 0 &&
          plusIdx == trimmed.length - 1) {
        segment = '+';
        start = trimmed.length + 1;
      } else {
        segment = trimmed.substring(start, plusIdx).trim();
        start = plusIdx + 1;
        if (start == trimmed.length) {
          mainKey = 'Equal';
          break;
        }
      }
      if (segment.isEmpty) continue;
      final lower = segment.toLowerCase();
      if (lower == 'alt' || lower == 'option' || lower == 'opt') {
        hasAlt = true;
      } else if (lower == 'meta' ||
          lower == 'cmd' ||
          lower == 'command' ||
          lower == 'ctrl' ||
          lower == 'control' ||
          lower == 'super') {
        hasMeta = true;
      } else if (lower == 'shift') {
        hasShift = true;
      } else {
        mainKey = _normalizeKeyToken(segment);
      }
    }

    if (mainKey == null || mainKey.isEmpty) return '';
    final parts = <String>[
      if (hasAlt) 'Alt',
      if (hasMeta) 'Meta',
      if (hasShift) 'Shift',
      mainKey,
    ];
    return parts.join('+');
  }

  static bool _isPureModifierKey(LogicalKeyboardKey key) =>
      key == LogicalKeyboardKey.controlLeft ||
      key == LogicalKeyboardKey.controlRight ||
      key == LogicalKeyboardKey.metaLeft ||
      key == LogicalKeyboardKey.metaRight ||
      key == LogicalKeyboardKey.altLeft ||
      key == LogicalKeyboardKey.altRight ||
      key == LogicalKeyboardKey.shiftLeft ||
      key == LogicalKeyboardKey.shiftRight ||
      key == LogicalKeyboardKey.superKey ||
      key == LogicalKeyboardKey.fn;

  static final Map<LogicalKeyboardKey, String> _logicalKeyTokens =
      <LogicalKeyboardKey, String>{
        LogicalKeyboardKey.space: 'Space',
        LogicalKeyboardKey.tab: 'Tab',
        LogicalKeyboardKey.enter: 'Enter',
        LogicalKeyboardKey.numpadEnter: 'Enter',
        LogicalKeyboardKey.escape: 'Escape',
        LogicalKeyboardKey.backspace: 'Backspace',
        LogicalKeyboardKey.delete: 'Delete',
        LogicalKeyboardKey.insert: 'Insert',
        LogicalKeyboardKey.capsLock: 'CapsLock',
        LogicalKeyboardKey.home: 'Home',
        LogicalKeyboardKey.end: 'End',
        LogicalKeyboardKey.pageUp: 'PageUp',
        LogicalKeyboardKey.pageDown: 'PageDown',
        LogicalKeyboardKey.arrowUp: 'ArrowUp',
        LogicalKeyboardKey.arrowDown: 'ArrowDown',
        LogicalKeyboardKey.arrowLeft: 'ArrowLeft',
        LogicalKeyboardKey.arrowRight: 'ArrowRight',
        LogicalKeyboardKey.equal: 'Equal',
        LogicalKeyboardKey.add: 'Equal',
        LogicalKeyboardKey.numpadAdd: 'Equal',
        LogicalKeyboardKey.minus: 'Minus',
        LogicalKeyboardKey.numpadSubtract: 'Minus',
        LogicalKeyboardKey.comma: 'Comma',
        LogicalKeyboardKey.period: 'Period',
        LogicalKeyboardKey.slash: 'Slash',
        LogicalKeyboardKey.bracketLeft: 'BracketLeft',
        LogicalKeyboardKey.bracketRight: 'BracketRight',
        LogicalKeyboardKey.semicolon: 'Semicolon',
        LogicalKeyboardKey.quote: 'Quote',
        LogicalKeyboardKey.backquote: 'Backquote',
        LogicalKeyboardKey.backslash: 'Backslash',
        LogicalKeyboardKey.f1: 'F1',
        LogicalKeyboardKey.f2: 'F2',
        LogicalKeyboardKey.f3: 'F3',
        LogicalKeyboardKey.f4: 'F4',
        LogicalKeyboardKey.f5: 'F5',
        LogicalKeyboardKey.f6: 'F6',
        LogicalKeyboardKey.f7: 'F7',
        LogicalKeyboardKey.f8: 'F8',
        LogicalKeyboardKey.f9: 'F9',
        LogicalKeyboardKey.f10: 'F10',
        LogicalKeyboardKey.f11: 'F11',
        LogicalKeyboardKey.f12: 'F12',
      };

  /// Captures a canonical chord string from a live hardware [KeyEvent], or `null` for modifier-only keys.
  static String? chordFromKeyEvent(KeyEvent event) {
    if (event is! KeyDownEvent) return null;
    final key = event.logicalKey;
    if (_isPureModifierKey(key)) return null;

    String? mainToken = _logicalKeyTokens[key];
    if (mainToken == null) {
      final label = key.keyLabel.trim();
      if (label.isNotEmpty) {
        mainToken = _normalizeKeyToken(label);
      }
    }
    if (mainToken == null || mainToken.isEmpty) return null;

    final hw = HardwareKeyboard.instance;
    final parts = <String>[
      if (hw.isAltPressed) 'Alt',
      if (hw.isControlPressed || hw.isMetaPressed) 'Meta',
      if (hw.isShiftPressed) 'Shift',
      mainToken,
    ];
    return normalizeChord(parts.join('+'));
  }

  /// Formats a canonical or raw shortcut chord for user display (`Cmd+` on macOS/iOS, `Ctrl+` on Linux/Windows).
  static String formatDisplayChord(String chord, {TargetPlatform? platform}) {
    final trimmed = chord.trim();
    if (trimmed.isEmpty) return '';
    if (trimmed == 'Unbound') return 'Unbound';
    final canonical = normalizeChord(trimmed);
    final source = canonical.isNotEmpty ? canonical : trimmed;
    final resolvedPlatform = platform ?? defaultTargetPlatform;
    final isApple =
        resolvedPlatform == TargetPlatform.macOS ||
        resolvedPlatform == TargetPlatform.iOS;
    final primaryModifier = isApple ? 'Cmd' : 'Ctrl';

    final formatted = <String>[];
    for (final part in source.split('+')) {
      if (part.isEmpty) continue;
      if (part == 'Meta' ||
          part == 'Control' ||
          part == 'Cmd' ||
          part == 'Ctrl') {
        formatted.add(primaryModifier);
      } else if (part == 'Alt' || part == 'Shift') {
        formatted.add(part);
      } else if (part.length == 4 &&
          part.startsWith('Key') &&
          _isAsciiLetter(part.codeUnitAt(3))) {
        formatted.add(part.substring(3).toUpperCase());
      } else if (part.length == 6 &&
          part.startsWith('Digit') &&
          _isAsciiDigit(part.codeUnitAt(5))) {
        formatted.add(part.substring(5));
      } else {
        formatted.add(switch (part) {
          'Equal' || 'Equals' => '=',
          'Minus' => '-',
          'Comma' => ',',
          'Period' => '.',
          'Slash' => '/',
          'BracketLeft' => '[',
          'BracketRight' => ']',
          'Semicolon' => ';',
          'Quote' => "'",
          'Backquote' => '`',
          'Backslash' => '\\',
          'ArrowUp' => 'Up',
          'ArrowDown' => 'Down',
          'ArrowLeft' => 'Left',
          'ArrowRight' => 'Right',
          _ => part,
        });
      }
    }
    return formatted.join('+');
  }

  static bool _hasCommandOrAltModifier(String canonicalChord) =>
      canonicalChord.contains('Meta+') || canonicalChord.contains('Alt+');

  static StudioShortcutAction? _resolveShortcutActionId(String id) {
    if (id == 'split_clip') return StudioShortcutAction.splitAtPlayhead;
    return StudioShortcutAction.fromActionId(id);
  }

  static StudioAction? _resolveStudioActionId(String id) {
    if (id == 'action.split') return StudioAction.toolRazorSplit;
    for (final act in StudioAction.values) {
      if (act.actionId == id || act.name == id) return act;
    }
    return null;
  }

  void setProfile(KeymapProfilePreset profile, {bool notify = true}) {
    _activeProfile = profile;
    _loadProfileBindings(profile);
    if (notify) {
      notifyListeners();
    }
  }

  void setDawPreset(DawKeymapPreset preset) {
    switch (preset) {
      case DawKeymapPreset.defaultPreset:
        _activeProfile = KeymapProfilePreset.tonaPro;
      case DawKeymapPreset.ableton:
        _activeProfile = KeymapProfilePreset.abletonLive12;
      case DawKeymapPreset.bitwig:
        _activeProfile = KeymapProfilePreset.bitwigStudio5;
    }
    _loadProfileBindings(_activeProfile);
    notifyListeners();
  }

  /// Clears all custom/unbound overrides and reloads the active profile's factory defaults.
  void clearCustomBindings({bool notify = true}) {
    _customActionBindings.clear();
    _loadProfileBindings(_activeProfile);
    if (notify) {
      notifyListeners();
    }
  }

  /// Replaces the full custom binding map atomically and reloads profile bindings.
  void replaceCustomBindings(
    Map<String, String> overrides, {
    bool notify = true,
  }) {
    _customActionBindings.clear();
    for (final entry in overrides.entries) {
      final raw = entry.value.trim();
      final shortcutAct = _resolveShortcutActionId(entry.key);
      final canonicalKey = shortcutAct?.actionId ?? entry.key;
      _customActionBindings[canonicalKey] =
          raw.isEmpty ? '' : normalizeChord(raw);
    }
    _loadProfileBindings(_activeProfile);
    if (notify) {
      notifyListeners();
    }
  }

  /// Restores a single [action] to the active profile's default binding.
  void resetActionToDefault(StudioShortcutAction action, {bool notify = true}) {
    _customActionBindings.remove(action.actionId);
    final mapped = mapShortcutToStudioAction(action);
    if (mapped != null) {
      _customActionBindings.remove(mapped.actionId);
    }
    _loadProfileBindings(_activeProfile);
    if (notify) {
      notifyListeners();
    }
  }

  /// Explicitly unbinds [action] and records an empty-chord override so Save/reload never resurrects its default.
  void unbindAction(StudioShortcutAction action, {bool notify = true}) {
    _activeConflicts.removeWhere(
      (c) => c.firstAction == action || c.secondAction == action,
    );
    _customActionBindings[action.actionId] = '';
    final mapped = mapShortcutToStudioAction(action);
    if (mapped != null) {
      _customActionBindings.remove(mapped.actionId);
    }
    _unbindActionChords(action);
    if (notify) {
      notifyListeners();
    }
  }

  void _unbindActionChords(StudioShortcutAction action) {
    final removedChords = <String>[
      for (final entry in _chordToShortcutAction.entries)
        if (entry.value == action) entry.key,
    ];
    for (final chord in removedChords) {
      _chordToShortcutAction.remove(chord);
    }
    final mapped = mapShortcutToStudioAction(action);
    if (mapped != null) {
      _chordToAction.removeWhere(
        (String k, StudioAction v) =>
            v == mapped &&
            (removedChords.contains(k) ||
                !_customActionBindings.containsKey(mapped.actionId)),
      );
    }
  }

  /// Binds a custom shortcut for either [StudioShortcutAction] or [StudioAction] (M6.4 / M28.2).
  void bindCustomShortcut(String keyChord, KeymapBindableAction action) {
    final normalized = normalizeChord(keyChord);
    if (normalized.isEmpty) return;
    switch (action) {
      case final StudioShortcutAction shortcutAction:
        bindShortcut(normalized, shortcutAction, force: true);
      case final StudioAction studioAction:
        _chordToAction.removeWhere((_, StudioAction v) => v == studioAction);
        _chordToAction[normalized] = studioAction;
        _customActionBindings[studioAction.actionId] = normalized;
        final mappedShortcut = mapStudioActionToShortcut(studioAction);
        if (mappedShortcut != null) {
          _chordToShortcutAction.removeWhere(
            (_, StudioShortcutAction v) => v == mappedShortcut,
          );
          _chordToShortcutAction[normalized] = mappedShortcut;
          _customActionBindings[mappedShortcut.actionId] = normalized;
        } else {
          _chordToShortcutAction.remove(normalized);
        }
        notifyListeners();
    }
  }

  /// Binds [chord] to [action]. If [force] is false and a conflict exists, returns the conflict without applying.
  KeymapConflict? bindShortcut(
    String chord,
    StudioShortcutAction action, {
    bool force = true,
    bool notify = true,
  }) {
    final normalized = normalizeChord(chord);
    if (normalized.isEmpty) return null;
    final conflict = detectShortcutConflict(normalized, action);
    if (conflict != null) {
      _activeConflicts.removeWhere((c) => c.chord == conflict.chord);
      _activeConflicts.add(conflict);
      if (!force) {
        return conflict;
      }
    } else {
      _activeConflicts.removeWhere((c) => c.chord == normalized);
    }
    _unbindActionChords(action);
    _chordToShortcutAction[normalized] = action;
    _customActionBindings[action.actionId] = normalized;
    final mapped = mapShortcutToStudioAction(action);
    if (mapped != null) {
      _chordToAction[normalized] = mapped;
    } else {
      _chordToAction.remove(normalized);
    }
    if (notify) {
      notifyListeners();
    }
    return conflict;
  }

  /// Removes any binding for [chord] and persists default-chord unbinds across profile reloads.
  void unbindShortcut(String chord) {
    final normalized = normalizeChord(chord);
    if (normalized.isEmpty) return;
    _activeConflicts.removeWhere((c) => c.chord == normalized);
    final removed = _chordToShortcutAction.remove(normalized);
    final removedAction = _chordToAction.remove(normalized);
    if (removed != null) {
      final existingCustom = _customActionBindings[removed.actionId];
      if (existingCustom == normalized) {
        _customActionBindings.remove(removed.actionId);
      } else {
        _customActionBindings[removed.actionId] = '';
      }
      final mapped = mapShortcutToStudioAction(removed);
      if (mapped != null &&
          _customActionBindings[mapped.actionId] == normalized) {
        _customActionBindings.remove(mapped.actionId);
      }
    } else if (removedAction != null) {
      if (_customActionBindings[removedAction.actionId] == normalized) {
        _customActionBindings.remove(removedAction.actionId);
      } else {
        _customActionBindings[removedAction.actionId] = '';
      }
    }
    if (removed != null || removedAction != null) {
      notifyListeners();
    }
  }

  /// Detects conflicting bindings across current keymap (M6.4).
  List<KeymapConflict> detectConflicts() {
    if (_activeConflicts.isNotEmpty) {
      return List<KeymapConflict>.unmodifiable(_activeConflicts);
    }
    return KeymapConflictDetector.detectConflicts(
      baseBindings: _chordToShortcutAction,
    );
  }

  /// Scans [candidateBindings] or returns active conflicts.
  List<KeymapConflict> detectAllConflicts([
    Map<String, StudioShortcutAction>? candidateBindings,
  ]) {
    if (candidateBindings == null) {
      return List<KeymapConflict>.unmodifiable(_activeConflicts);
    }
    final conflicts = <KeymapConflict>[];
    final seen = <String, StudioShortcutAction>{};
    for (final entry in candidateBindings.entries) {
      final normalized = normalizeChord(entry.key);
      if (normalized.isEmpty) continue;
      if (seen.containsKey(normalized) && seen[normalized] != entry.value) {
        final existing = seen[normalized]!;
        conflicts.add(
          KeymapConflict(
            chord: normalized,
            firstAction: existing,
            secondAction: entry.value,
            message:
                'Key chord "$normalized" is already assigned to "${existing.label}" (attempted: "${entry.value.label}")',
          ),
        );
      } else {
        seen[normalized] = entry.value;
      }
    }
    return conflicts;
  }

  /// Checks whether binding [chord] to [action] would cause a conflict.
  bool hasConflict(String chord, StudioShortcutAction action) =>
      detectShortcutConflict(chord, action) != null;

  /// Detects whether assigning [incomingAction] to [chord] causes a collision (M6.4).
  KeymapConflict? detectShortcutConflict(
    String chord,
    StudioShortcutAction incomingAction,
  ) {
    final normalized = normalizeChord(chord);
    if (normalized.isEmpty) return null;
    final existing = _chordToShortcutAction[normalized];
    if (existing != null && existing != incomingAction) {
      return KeymapConflict(
        chord: normalized,
        firstAction: existing,
        secondAction: incomingAction,
        message:
            'Key chord "$normalized" is already assigned to "${existing.label}" (attempted: "${incomingAction.label}")',
      );
    }
    return null;
  }

  VoidCallback? onPopOutFloatingWindow;

  /// Resolves a key chord to a [StudioAction] for the studio app shell.
  StudioAction? resolveShortcut(
    String keyChord, {
    bool isTextEditorFocused = false,
  }) {
    final normalized = normalizeChord(keyChord);
    if (normalized.isEmpty) return null;
    if (isTextEditorFocused && !_hasCommandOrAltModifier(normalized)) {
      return null;
    }
    final action = _chordToAction[normalized];
    if (action == StudioAction.popOutFloatingWindow) {
      onPopOutFloatingWindow?.call();
    }
    return action;
  }

  /// Resolves a key chord to a canonical typed [StudioShortcutAction] (M6.4).
  StudioShortcutAction? resolveShortcutAction(
    String keyChord, {
    bool isTextEditorFocused = false,
    bool isTextInputFocused = false,
  }) {
    final normalized = normalizeChord(keyChord);
    if (normalized.isEmpty) return null;
    final focused = isTextEditorFocused || isTextInputFocused;
    if (focused && !_hasCommandOrAltModifier(normalized)) {
      return null;
    }
    final action = _chordToShortcutAction[normalized];
    if (action == null) return null;
    if (focused &&
        action.textFocusPolicy == ActionFocusPolicy.yieldToTextInput &&
        !_hasCommandOrAltModifier(normalized)) {
      return null;
    }
    return action;
  }

  /// Resolves workspace zoom preset shortcuts (`Alt+1..5`) when text input is not focused.
  StudioShortcutAction? resolvePresetShortcut(
    String chord, {
    bool? isTextInputFocused,
  }) {
    final bool focused =
        isTextInputFocused ?? TextFocusPolicy.isTextInputFocused();
    if (focused) return null;
    final action = resolveShortcutAction(chord);
    if (action != null && action.zoomPixelsPerBeat > 0.0) {
      return action;
    }
    return null;
  }

  void _applyStoredCustomOverrides() {
    if (_customActionBindings.isEmpty) return;
    for (final entry in _customActionBindings.entries) {
      final shortcutAction = _resolveShortcutActionId(entry.key);
      final chord = entry.value.isEmpty ? '' : normalizeChord(entry.value);
      if (shortcutAction != null) {
        _unbindActionChords(shortcutAction);
        if (chord.isNotEmpty) {
          _chordToShortcutAction[chord] = shortcutAction;
          final mapped = mapShortcutToStudioAction(shortcutAction);
          if (mapped != null) {
            _chordToAction[chord] = mapped;
          } else {
            _chordToAction.remove(chord);
          }
        }
        continue;
      }
      final studioAction = _resolveStudioActionId(entry.key);
      if (studioAction != null) {
        _chordToAction.removeWhere((_, StudioAction v) => v == studioAction);
        if (chord.isNotEmpty) {
          _chordToAction[chord] = studioAction;
          final mappedShortcut = mapStudioActionToShortcut(studioAction);
          if (mappedShortcut != null) {
            _chordToShortcutAction.removeWhere(
              (_, StudioShortcutAction v) => v == mappedShortcut,
            );
            _chordToShortcutAction[chord] = mappedShortcut;
          } else {
            _chordToShortcutAction.remove(chord);
          }
        }
      }
    }
  }

  void _loadProfileBindings(KeymapProfilePreset profile) {
    _activeConflicts.clear();
    _loadDawPresetBindings(profile.toDawPreset);

    _chordToAction
      ..clear()
      ..addAll(<String, StudioAction>{
        'Space': StudioAction.togglePlayPause,
        'Shift+Space': StudioAction.continueAtCursor,
        'F9': StudioAction.toggleGlobalRecord,
        'Meta+Shift+KeyC': StudioAction.captureRetroactiveMidi,
        'Meta+KeyL': StudioAction.toggleLoop,
        'Tab': StudioAction.switchArrangeSession,
        'Shift+Tab': StudioAction.switchClipDevice,
        'Alt+Meta+KeyD': StudioAction.toggleDualStackedDetail,
        'Alt+Meta+KeyM': StudioAction.toggleInPlaceMixer,
        'Alt+Meta+KeyB': StudioAction.toggleBrowser,
        'Alt+Meta+KeyC': StudioAction.toggleCodeDrawer,
        'Alt+Meta+KeyI': StudioAction.toggleInspector,
        'Alt+Meta+KeyP': StudioAction.toggleCoProducerAi,
        'Alt+Meta+KeyW': StudioAction.popOutFloatingWindow,
        'KeyA': StudioAction.toggleAutomationLanes,
        'KeyV': StudioAction.toolPointerSelect,
        'KeyB': StudioAction.toolPencilDraw,
        'KeyC': StudioAction.toolRazorSplit,
        'Meta+KeyE': StudioAction.toolRazorSplit,
        'KeyS': StudioAction.toolSlipContent,
        'KeyW': StudioAction.toolWarpMarker,
        'Meta+KeyD': StudioAction.duplicateSelection,
        'Meta+KeyJ': StudioAction.consolidateToVstem,
        'Meta+KeyU': StudioAction.quantizeToGrid,
        'KeyR': StudioAction.reverseSampleClip,
        'Meta+Digit1': StudioAction.narrowGrid,
        'Meta+Digit2': StudioAction.widenGrid,
        'Meta+Digit3': StudioAction.toggleTripletGrid,
        'Meta+Digit4': StudioAction.toggleMagneticSnap,
        'Meta+KeyM': StudioAction.toggleMidiLearn,
        'KeyM': StudioAction.toggleComputerMidiKeyboard,
        'CapsLock': StudioAction.toggleComputerMidiKeyboard,
        'Alt+KeyK': StudioAction.toggleComputerMidiKeyboard,
      });

    switch (profile) {
      case KeymapProfilePreset.tonaPro:
      case KeymapProfilePreset.abletonLive12:
        break;
      case KeymapProfilePreset.flStudio24:
        _chordToAction['F5'] = StudioAction.switchArrangeSession;
        _chordToAction['F7'] = StudioAction.switchClipDevice;
        _chordToAction['F9'] = StudioAction.toggleInPlaceMixer;
        _chordToAction['Meta+KeyB'] = StudioAction.duplicateSelection;
        _chordToAction['Meta+KeyQ'] = StudioAction.quantizeToGrid;
        _chordToShortcutAction['F5'] = StudioShortcutAction.switchViewArrange;
        _chordToShortcutAction['F7'] = StudioShortcutAction.switchViewPerform;
        _chordToShortcutAction['F9'] = StudioShortcutAction.switchViewMix;
        _chordToShortcutAction['Meta+KeyB'] = StudioShortcutAction.duplicate;
        _chordToShortcutAction['Meta+KeyQ'] = StudioShortcutAction.quantize;
      case KeymapProfilePreset.logicPro11:
        _chordToAction['KeyX'] = StudioAction.toggleInPlaceMixer;
        _chordToAction['KeyE'] = StudioAction.toggleDualStackedDetail;
        _chordToAction['KeyI'] = StudioAction.toggleInspector;
        _chordToAction['Meta+KeyR'] = StudioAction.duplicateSelection;
        _chordToAction['KeyQ'] = StudioAction.quantizeToGrid;
        _chordToShortcutAction['KeyR'] = StudioShortcutAction.record;
        _chordToShortcutAction['KeyX'] = StudioShortcutAction.switchViewMix;
        _chordToShortcutAction['KeyE'] = StudioShortcutAction.toggleDetailTray;
        _chordToShortcutAction['KeyI'] = StudioShortcutAction.toggleInspector;
        _chordToShortcutAction['Meta+KeyR'] = StudioShortcutAction.duplicate;
        _chordToShortcutAction['KeyQ'] = StudioShortcutAction.quantize;
        _chordToShortcutAction['Meta+KeyT'] =
            StudioShortcutAction.splitAtPlayhead;
      case KeymapProfilePreset.proTools:
        _chordToAction['KeyB'] = StudioAction.toolRazorSplit;
        _chordToAction['Equal'] = StudioAction.toggleInPlaceMixer;
        _chordToShortcutAction['KeyB'] = StudioShortcutAction.splitAtPlayhead;
      case KeymapProfilePreset.bitwigStudio5:
        _chordToAction['KeyS'] = StudioAction.toolRazorSplit;
        _chordToAction['KeyI'] = StudioAction.toggleInspector;
    }

    _applyStoredCustomOverrides();
  }

  void _loadDawPresetBindings(DawKeymapPreset preset) {
    _chordToShortcutAction
      ..clear()
      ..addAll(canonicalShortcutBindingsFor(preset));
  }

  /// Single canonical shortcut binding table for [preset] delegated to [DawKeymapPreset.defaultBindingsFor].
  static Map<String, StudioShortcutAction> canonicalShortcutBindingsFor(
    DawKeymapPreset preset,
  ) => DawKeymapPreset.defaultBindingsFor(preset);

  /// Maps [StudioShortcutAction] to canonical [StudioAction] for app shell dispatch.
  ///
  /// Actions with dedicated direct handlers (`stopAndReturn`, `zoomIn`, `zoomOut`)
  /// intentionally return `null` so they never collide with `continueAtCursor` or
  /// grid-subdivision mutations (`narrowGrid` / `widenGrid`).
  static StudioAction? mapShortcutToStudioAction(StudioShortcutAction action) {
    switch (action) {
      case StudioShortcutAction.playStop:
        return StudioAction.togglePlayPause;
      case StudioShortcutAction.record:
        return StudioAction.toggleGlobalRecord;
      case StudioShortcutAction.toggleLoop:
        return StudioAction.toggleLoop;
      case StudioShortcutAction.splitAtPlayhead:
        return StudioAction.toolRazorSplit;
      case StudioShortcutAction.duplicate:
        return StudioAction.duplicateSelection;
      case StudioShortcutAction.quantize:
        return StudioAction.quantizeToGrid;
      case StudioShortcutAction.consolidate:
        return StudioAction.consolidateToVstem;
      case StudioShortcutAction.switchViewArrange:
        return StudioAction.switchArrangeSession;
      case StudioShortcutAction.switchViewPerform:
        return StudioAction.switchClipDevice;
      case StudioShortcutAction.switchViewMix:
        return StudioAction.toggleInPlaceMixer;
      case StudioShortcutAction.toggleBrowser:
        return StudioAction.toggleBrowser;
      case StudioShortcutAction.toggleDetailTray:
        return StudioAction.toggleDualStackedDetail;
      case StudioShortcutAction.toggleCodeEditor:
        return StudioAction.toggleCodeDrawer;
      case StudioShortcutAction.toggleInspector:
        return StudioAction.toggleInspector;
      case StudioShortcutAction.toggleAiDrawer:
        return StudioAction.toggleCoProducerAi;
      case StudioShortcutAction.midiLearn:
        return StudioAction.toggleMidiLearn;
      case StudioShortcutAction(name: 'toggleComputerMidiKeyboard'):
        return StudioAction.toggleComputerMidiKeyboard;
      case StudioShortcutAction.stopAndReturn:
      case StudioShortcutAction.zoomIn:
      case StudioShortcutAction.zoomOut:
      default:
        return null;
    }
  }

  /// Maps [StudioAction] to [StudioShortcutAction].
  static StudioShortcutAction? mapStudioActionToShortcut(StudioAction action) {
    switch (action) {
      case StudioAction.togglePlayPause:
        return StudioShortcutAction.playStop;
      case StudioAction.toggleGlobalRecord:
        return StudioShortcutAction.record;
      case StudioAction.toggleLoop:
        return StudioShortcutAction.toggleLoop;
      case StudioAction.toolRazorSplit:
        return StudioShortcutAction.splitAtPlayhead;
      case StudioAction.duplicateSelection:
        return StudioShortcutAction.duplicate;
      case StudioAction.quantizeToGrid:
        return StudioShortcutAction.quantize;
      case StudioAction.consolidateToVstem:
        return StudioShortcutAction.consolidate;
      case StudioAction.switchArrangeSession:
        return StudioShortcutAction.switchViewArrange;
      case StudioAction.switchClipDevice:
        return StudioShortcutAction.switchViewPerform;
      case StudioAction.toggleInPlaceMixer:
        return StudioShortcutAction.switchViewMix;
      case StudioAction.toggleBrowser:
        return StudioShortcutAction.toggleBrowser;
      case StudioAction.toggleDualStackedDetail:
        return StudioShortcutAction.toggleDetailTray;
      case StudioAction.toggleCodeDrawer:
        return StudioShortcutAction.toggleCodeEditor;
      case StudioAction.toggleInspector:
        return StudioShortcutAction.toggleInspector;
      case StudioAction.toggleCoProducerAi:
        return StudioShortcutAction.toggleAiDrawer;
      case StudioAction.toggleMidiLearn:
        return StudioShortcutAction.midiLearn;
      case StudioAction.toggleComputerMidiKeyboard:
        return StudioShortcutAction.toggleComputerMidiKeyboard;
      case StudioAction.continueAtCursor:
      case StudioAction.narrowGrid:
      case StudioAction.widenGrid:
      default:
        return null;
    }
  }
}
