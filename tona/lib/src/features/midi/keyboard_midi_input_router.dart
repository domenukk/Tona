import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/models/studio_preferences_models.dart';
import 'chord_assist_engine.dart';
import 'midi_hardware_service.dart';
import 'midi_models.dart';
import 'voice_allocator.dart';

/// Routes computer keyboard typing into musical MIDI notes and pad triggers.
///
/// Implements standard DAW musical typing:
/// - White keys: `A` (C4), `S` (D4), `D` (E4), `F` (F4), `G` (G4), `H` (A4), `J` (B4), `K` (C5)
/// - Black keys: `W` (C#4), `E` (D#4), `T` (F#4), `Y` (G#4), `U` (A#4)
/// - Octave shifting: `Z` (octave down), `X` (octave up)
/// - Arming toggle: `CapsLock`
///
/// Yields keystrokes whenever a text input field ([EditableText]) has focus.
class KeyboardMidiInputRouter extends ChangeNotifier {
  KeyboardMidiInputRouter({
    this.controller,
    VoiceAllocator? voiceAllocator,
    bool initiallyArmed = false,
    int initialBaseOctave = 4,
    this.textInputFocusPredicate,
  }) : voiceAllocator = voiceAllocator ?? VoiceAllocator(),
       _isArmed = initiallyArmed,
       _explicitlyArmedByUser = initiallyArmed,
       _baseOctave = initialBaseOctave;

  static KeyboardMidiInputRouter? _singletonInstance;

  static KeyboardMidiInputRouter get instance =>
      _singletonInstance ??= KeyboardMidiInputRouter();

  @visibleForTesting
  static void resetInstance([KeyboardMidiInputRouter? testInstance]) {
    _singletonInstance?.dispose();
    _singletonInstance = testInstance ?? KeyboardMidiInputRouter();
  }

  TonaStudioController? controller;
  final VoiceAllocator voiceAllocator;

  /// Optional override predicate to test text-field focus yielding.
  bool Function()? textInputFocusPredicate;

  bool _isArmed;
  bool _explicitlyArmedByUser;
  final int _baseOctave;
  int _octaveShift = 0;
  double _velocity = 0.85;

  final Map<LogicalKeyboardKey, int> _activeKeyNotes =
      <LogicalKeyboardKey, int>{};
  final Map<LogicalKeyboardKey, List<int>> _activeChordNotes =
      <LogicalKeyboardKey, List<int>>{};

  /// One-finger Chord-Assist state (left-hand `1-4` qualities, `Q/R/V/B` extensions, `Key Lock`, `Bass`, `Voicing`).
  final ChordAssistController chordAssist = ChordAssistController();

  /// Optional callback fired whenever Chord-Assist resolves a triggered chord.
  void Function(ChordAssistResolvedChord chord)? onChordTriggered;

  static final Map<LogicalKeyboardKey, ChordAssistQuality> chordQualityKeyMap =
      <LogicalKeyboardKey, ChordAssistQuality>{
        LogicalKeyboardKey.digit1: ChordAssistQuality.dim,
        LogicalKeyboardKey.digit2: ChordAssistQuality.minor,
        LogicalKeyboardKey.digit3: ChordAssistQuality.major,
        LogicalKeyboardKey.digit4: ChordAssistQuality.sus,
      };

  static final Map<LogicalKeyboardKey, ChordAssistExtension>
  chordExtensionKeyMap = <LogicalKeyboardKey, ChordAssistExtension>{
    LogicalKeyboardKey.keyQ: ChordAssistExtension.sixth,
    LogicalKeyboardKey.keyR: ChordAssistExtension.minor7,
    LogicalKeyboardKey.keyV: ChordAssistExtension.major7,
    LogicalKeyboardKey.keyB: ChordAssistExtension.ninth,
  };

  /// Whether Musical Typing is currently armed.
  bool get isArmed => _isArmed;

  /// Whether Musical Typing was explicitly armed via CapsLock or [setArmed]/[toggleArmed].
  bool get explicitlyArmedByUser => _explicitlyArmedByUser;

  /// Base octave (default 4, where note A = C4).
  int get baseOctave => _baseOctave;

  /// Current octave transposition relative to base octave (-3..+3).
  int get octaveShift => _octaveShift;

  /// Effective active octave for the musical typing home row.
  int get currentOctave => _baseOctave + _octaveShift;

  /// Active default velocity (0.0..1.0).
  double get velocity => _velocity;

  /// Currently sounding MIDI notes held down by computer keyboard keys.
  Map<LogicalKeyboardKey, int> get activeKeyNotes =>
      Map<LogicalKeyboardKey, int>.unmodifiable(_activeKeyNotes);

  /// Callbacks for note dispatch hooks.
  void Function(
    int noteNumber,
    double velocity,
    String noteName,
    double freqHz,
  )?
  onNoteOn;
  void Function(int noteNumber, String noteName)? onNoteOff;
  void Function(int octaveShift)? onOctaveChanged;
  void Function(bool armed)? onArmedChanged;

  /// Canonical mapping from computer keyboard keys to semitone offsets from root C.
  static final Map<LogicalKeyboardKey, int> noteKeyMap =
      <LogicalKeyboardKey, int>{
        LogicalKeyboardKey.keyA: 0, // C
        LogicalKeyboardKey.keyW: 1, // C#
        LogicalKeyboardKey.keyS: 2, // D
        LogicalKeyboardKey.keyE: 3, // D#
        LogicalKeyboardKey.keyD: 4, // E
        LogicalKeyboardKey.keyF: 5, // F
        LogicalKeyboardKey.keyT: 6, // F#
        LogicalKeyboardKey.keyG: 7, // G
        LogicalKeyboardKey.keyY: 8, // G#
        LogicalKeyboardKey.keyH: 9, // A
        LogicalKeyboardKey.keyU: 10, // A#
        LogicalKeyboardKey.keyJ: 11, // B
        LogicalKeyboardKey.keyK: 12, // C (next octave)
      };

  /// Toggles arming of keyboard musical typing.
  void toggleArmed([bool? armed]) {
    _isArmed = armed ?? !_isArmed;
    _explicitlyArmedByUser = _isArmed;
    if (!_isArmed) {
      releaseAllActiveKeys();
    }
    onArmedChanged?.call(_isArmed);
    notifyListeners();
  }

  /// Sets arming state explicitly.
  void setArmed(bool armed) {
    _explicitlyArmedByUser = armed;
    if (_isArmed != armed) {
      _isArmed = armed;
      if (!_isArmed) {
        releaseAllActiveKeys();
      }
      onArmedChanged?.call(_isArmed);
      notifyListeners();
    }
  }

  /// Shifts the musical typing keyboard down one octave (-12 semitones).
  void octaveDown() {
    if (_octaveShift > -3) {
      _octaveShift -= 1;
      onOctaveChanged?.call(_octaveShift);
      notifyListeners();
    }
  }

  /// Shifts the musical typing keyboard up one octave (+12 semitones).
  void octaveUp() {
    if (_octaveShift < 3) {
      _octaveShift += 1;
      onOctaveChanged?.call(_octaveShift);
      notifyListeners();
    }
  }

  /// Resets octave shift to 0.
  void resetOctave() {
    if (_octaveShift != 0) {
      _octaveShift = 0;
      onOctaveChanged?.call(_octaveShift);
      notifyListeners();
    }
  }

  /// Adjusts default note velocity (0.0..1.0).
  void setVelocity(double v) {
    _velocity = v.clamp(0.0, 1.0);
    notifyListeners();
  }

  /// Computes the exact MIDI note number for a given mapped key chord.
  int? computeNoteForKey(LogicalKeyboardKey key) {
    final semitoneOffset = noteKeyMap[key];
    if (semitoneOffset == null) return null;

    final effOctave = (currentOctave + 1).clamp(0, 10);
    final midi = effOctave * 12 + semitoneOffset;
    return midi.clamp(0, 127);
  }

  /// Checks if any text input field ([EditableText]) currently has primary focus.
  bool isTextInputFocused([BuildContext? context]) {
    if (textInputFocusPredicate != null) {
      return textInputFocusPredicate!();
    }

    if (TextFocusPolicy.isTextInputFocused()) {
      return true;
    }

    final primaryFocus = FocusManager.instance.primaryFocus;
    if (primaryFocus == null) return false;

    final widget = primaryFocus.context?.widget;
    if (widget is EditableText) return true;

    final element = primaryFocus.context;
    if (element != null) {
      bool isEditable = false;
      element.visitAncestorElements((Element el) {
        if (el.widget is EditableText) {
          isEditable = true;
          return false;
        }
        return true;
      });
      if (isEditable) return true;
    }

    return false;
  }

  /// Processes a keyboard event from Flutter's focus tree or hardware key listener.
  KeyEventResult handleKeyEvent(KeyEvent event, [BuildContext? context]) {
    // 1. CapsLock toggles musical typing armed state
    if (event is KeyDownEvent &&
        event.logicalKey == LogicalKeyboardKey.capsLock) {
      toggleArmed();
      return KeyEventResult.handled;
    }

    // 2. If musical typing is not armed, ignore
    if (!_isArmed) {
      return KeyEventResult.ignored;
    }

    // 2b. Always release any already-held note/chord on KeyUpEvent even when text
    // input focus or hardware modifiers became active while the note was held.
    if (event is KeyUpEvent && _activeKeyNotes.containsKey(event.logicalKey)) {
      _releaseLogicalKey(event.logicalKey);
      return KeyEventResult.handled;
    }

    // 3. If any text input field has focus, yield keystrokes to text editor
    if (isTextInputFocused(context)) {
      return KeyEventResult.ignored;
    }

    // 4. If modifier keys (Cmd, Ctrl, Alt) are pressed, yield to DAW shortcuts
    if (HardwareKeyboard.instance.isControlPressed ||
        HardwareKeyboard.instance.isMetaPressed ||
        HardwareKeyboard.instance.isAltPressed) {
      return KeyEventResult.ignored;
    }

    // 5. Octave transpose controls: Z (down), X (up)
    if (event.logicalKey == LogicalKeyboardKey.keyZ ||
        event.logicalKey == LogicalKeyboardKey.keyX) {
      if (event is KeyDownEvent) {
        if (event.logicalKey == LogicalKeyboardKey.keyZ) {
          octaveDown();
        } else {
          octaveUp();
        }
        return KeyEventResult.handled;
      }
      if (event is KeyRepeatEvent) {
        return KeyEventResult.handled;
      }
    }

    // 5b. Left-hand Chord-Assist quality (`1-4`) & extension (`Q/R/V/B`) modifiers
    if (chordAssist.enabled &&
        (chordQualityKeyMap.containsKey(event.logicalKey) ||
            chordExtensionKeyMap.containsKey(event.logicalKey))) {
      if (event is KeyDownEvent) {
        final quality = chordQualityKeyMap[event.logicalKey];
        if (quality != null) {
          chordAssist.toggleQuality(quality);
        } else {
          final ext = chordExtensionKeyMap[event.logicalKey];
          if (ext != null) {
            chordAssist.toggleExtension(ext);
          }
        }
        return KeyEventResult.handled;
      }
      if (event is KeyRepeatEvent) {
        return KeyEventResult.handled;
      }
    }

    // 6. Note key handling
    final semitone = noteKeyMap[event.logicalKey];
    if (semitone != null) {
      if (event is KeyRepeatEvent) {
        return KeyEventResult.handled;
      }
      if (event is KeyDownEvent) {
        // Prevent OS auto-repeat re-triggering Note-On
        if (_activeKeyNotes.containsKey(event.logicalKey)) {
          return KeyEventResult.handled;
        }

        final noteNumber = computeNoteForKey(event.logicalKey);
        if (noteNumber != null) {
          _triggerLogicalKey(event.logicalKey, noteNumber);
          return KeyEventResult.handled;
        }
      } else if (event is KeyUpEvent) {
        if (_releaseLogicalKey(event.logicalKey)) {
          return KeyEventResult.handled;
        }
      }
    }

    return KeyEventResult.ignored;
  }

  /// Triggers a note-on from an explicit pointer press on a visual musical typing key.
  ///
  /// Bypasses text-input focus and hardware modifier guards because the user
  /// directly clicked/tapped the visual piano key.
  bool triggerPointerKeyDown(LogicalKeyboardKey logicalKey) {
    if (!_isArmed) {
      return false;
    }
    if (_activeKeyNotes.containsKey(logicalKey)) {
      return true;
    }
    final noteNumber = computeNoteForKey(logicalKey);
    if (noteNumber == null) {
      return false;
    }
    _triggerLogicalKey(logicalKey, noteNumber);
    return true;
  }

  /// Releases a held note from a pointer tap-up or tap-cancel on a visual key.
  bool releasePointerKey(LogicalKeyboardKey logicalKey) =>
      _releaseLogicalKey(logicalKey);

  void _triggerLogicalKey(LogicalKeyboardKey key, int rootMidi) {
    _activeKeyNotes[key] = rootMidi;
    if (!chordAssist.enabled) {
      _activeChordNotes[key] = <int>[rootMidi];
      _dispatchNoteOn(rootMidi);
      return;
    }
    final ctrl = controller;
    if (ctrl != null && ctrl.lens.root.isNotEmpty) {
      chordAssist.syncSongKey(ctrl.lens.root, ctrl.lens.scale);
    }
    final resolved = chordAssist.resolveTrigger(rootMidi);
    final notes = resolved.allMidiNotes;
    _activeChordNotes[key] = notes;
    for (final midi in notes) {
      _dispatchNoteOn(midi);
    }
    onChordTriggered?.call(resolved);
  }

  bool _isPitchHeldByAnotherKey(int midi) =>
      _activeChordNotes.values.any((List<int> notes) => notes.contains(midi));

  bool _releaseLogicalKey(LogicalKeyboardKey key) {
    final rootNote = _activeKeyNotes.remove(key);
    final chordNotes = _activeChordNotes.remove(key);
    if (chordNotes != null && chordNotes.isNotEmpty) {
      for (final midi in chordNotes) {
        if (!_isPitchHeldByAnotherKey(midi)) {
          _dispatchNoteOff(midi);
        }
      }
      return true;
    }
    if (rootNote != null) {
      if (!_isPitchHeldByAnotherKey(rootNote)) {
        _dispatchNoteOff(rootNote);
      }
      return true;
    }
    return false;
  }

  void _dispatchNoteOn(int noteNumber) {
    final noteName = MidiNote.midiToNoteName(noteNumber);
    final freqHz = MidiNote.midiToFrequency(noteNumber);

    // Track active voice in voice allocator
    final selectedTrack = controller?.selectedInstrumentId;
    voiceAllocator.allocateVoice(
      noteNumber,
      _velocity,
      targetTrack: selectedTrack,
    );

    // Audio preview dispatch to controller
    final TonaStudioController? ctrl = controller;
    if (ctrl != null) {
      try {
        ctrl.playPreviewNote(
          pitch: noteNumber,
          velocity: _velocity,
          noteName: noteName,
          freqHz: freqHz,
        );
      } catch (err, stackTrace) {
        debugPrint(
          '[KeyboardMidiInputRouter] playPreviewNote error: $err\n$stackTrace',
        );
      }
    }

    // Broadcast standard MIDI note-on message
    MidiHardwareService.instance.injectMessage(
      MidiMessage.noteOn(
        channel: 1,
        note: noteNumber,
        velocity: _velocity,
        sourceDevice: 'MusicalTypingKeyboard',
      ),
    );

    onNoteOn?.call(noteNumber, _velocity, noteName, freqHz);
    notifyListeners();
  }

  void _dispatchNoteOff(int noteNumber) {
    final noteName = MidiNote.midiToNoteName(noteNumber);

    voiceAllocator.releaseVoice(noteNumber);

    final TonaStudioController? ctrl = controller;
    if (ctrl != null) {
      try {
        ctrl.stopPreviewNote(pitch: noteNumber, noteName: noteName);
      } catch (err, stackTrace) {
        debugPrint(
          '[KeyboardMidiInputRouter] stopPreviewNote error: $err\n$stackTrace',
        );
      }
    }

    MidiHardwareService.instance.injectMessage(
      MidiMessage.noteOff(
        channel: 1,
        note: noteNumber,
        velocity: 0.0,
        sourceDevice: 'MusicalTypingKeyboard',
      ),
    );

    onNoteOff?.call(noteNumber, noteName);
    notifyListeners();
  }

  /// Releases all held notes (e.g. when disarmed or window loses focus).
  void releaseAllActiveKeys() {
    if (_activeKeyNotes.isNotEmpty || _activeChordNotes.isNotEmpty) {
      final keys = _activeKeyNotes.keys.toSet()..addAll(_activeChordNotes.keys);
      for (final key in keys) {
        _releaseLogicalKey(key);
      }
      voiceAllocator.releaseAllVoices();
      notifyListeners();
    }
  }

  @override
  void dispose() {
    releaseAllActiveKeys();
    chordAssist.dispose();
    super.dispose();
  }
}
