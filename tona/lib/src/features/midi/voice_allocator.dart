import 'package:flutter/foundation.dart';

import 'midi_models.dart';

/// Represents a currently sounding synthesizer or sampler voice.
class ActiveMidiVoice {
  ActiveMidiVoice({
    required this.voiceId,
    required this.noteNumber,
    required this.velocity,
    required this.startTimeMs,
    this.targetTrack,
  });

  final int voiceId;
  final int noteNumber;
  final double velocity;
  final int startTimeMs;
  final String? targetTrack;

  String get noteName => MidiNote.midiToNoteName(noteNumber);
  double get frequencyHz => MidiNote.midiToFrequency(noteNumber);
}

/// Thread-safe polyphonic voice allocator with LRU voice stealing.
class VoiceAllocator extends ChangeNotifier {
  VoiceAllocator({this.maxPolyphony = 16});

  final int maxPolyphony;
  int _nextVoiceId = 1;

  final Map<int, ActiveMidiVoice> _activeVoices = <int, ActiveMidiVoice>{};

  Map<int, ActiveMidiVoice> get activeVoices =>
      Map<int, ActiveMidiVoice>.unmodifiable(_activeVoices);

  bool isNoteActive(int note) => _activeVoices.containsKey(note);

  ActiveMidiVoice allocateVoice(
    int noteNumber,
    double velocity, {
    String? targetTrack,
    int? timestampMs,
  }) {
    final now = timestampMs ?? DateTime.now().millisecondsSinceEpoch;

    // If max polyphony reached, steal oldest voice
    if (_activeVoices.length >= maxPolyphony &&
        !_activeVoices.containsKey(noteNumber)) {
      int? oldestNote;
      int? oldestTime;
      for (final entry in _activeVoices.entries) {
        if (oldestTime == null || entry.value.startTimeMs < oldestTime) {
          oldestTime = entry.value.startTimeMs;
          oldestNote = entry.key;
        }
      }
      if (oldestNote != null) {
        _activeVoices.remove(oldestNote);
      }
    }

    final voice = ActiveMidiVoice(
      voiceId: _nextVoiceId++,
      noteNumber: noteNumber,
      velocity: velocity,
      startTimeMs: now,
      targetTrack: targetTrack,
    );

    _activeVoices[noteNumber] = voice;
    notifyListeners();
    return voice;
  }

  ActiveMidiVoice? releaseVoice(int noteNumber) {
    final voice = _activeVoices.remove(noteNumber);
    if (voice != null) {
      notifyListeners();
    }
    return voice;
  }

  void releaseAllVoices() {
    if (_activeVoices.isNotEmpty) {
      _activeVoices.clear();
      notifyListeners();
    }
  }
}
