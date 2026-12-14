import 'dart:math' as math;

import 'package:flutter/foundation.dart';

/// Hardware MIDI CC soft-takeover pickup modes (`Track Group AI.1`).
enum TakeoverMode {
  immediate('Immediate', 'Jumps immediately to incoming hardware CC value'),
  pickupCross(
    'Pickup (Cross)',
    'Ignores CC movement until hardware crosses current parameter value',
  ),
  valueScaling(
    'Value Scaling',
    'Smoothly scales delta toward min/max endpoint',
  );

  const TakeoverMode(this.displayName, this.description);
  final String displayName;
  final String description;
}

/// Hardware MIDI CC Learn & Soft-Takeover Pickup Router (`Track Group AI.1`).
class MidiCcPickupRouter {
  MidiCcPickupRouter({
    this.mode = TakeoverMode.pickupCross,
    double initialNormalizedValue = 0.5,
  }) : _currentValue = initialNormalizedValue.clamp(0.0, 1.0);

  final TakeoverMode mode;
  double _currentValue;
  double? _lastHardwareValue;
  bool _isPickedUp = false;

  double get currentValue => _currentValue;
  bool get isPickedUp => _isPickedUp;

  /// Updates parameter value from GUI or automation, disengaging hardware pickup lock.
  void setParameterFromGui(double newNormalizedValue) {
    _currentValue = newNormalizedValue.clamp(0.0, 1.0);
    _isPickedUp = false;
    _lastHardwareValue = null;
  }

  /// Processes an incoming hardware CC normalized value (`0.0..1.0`).
  ///
  /// Under [TakeoverMode.pickupCross], ignores hardware sweeps until the physical
  /// controller crosses or touches [_currentValue].
  double processCcInput(double hardwareNormalizedValue) {
    final hw = hardwareNormalizedValue.clamp(0.0, 1.0);
    switch (mode) {
      case TakeoverMode.immediate:
        _isPickedUp = true;
        _currentValue = hw;
        _lastHardwareValue = hw;
        return _currentValue;
      case TakeoverMode.pickupCross:
        if (_isPickedUp) {
          _currentValue = hw;
          _lastHardwareValue = hw;
          return _currentValue;
        }
        final prev = _lastHardwareValue;
        _lastHardwareValue = hw;
        if ((hw - _currentValue).abs() <= 0.01) {
          _isPickedUp = true;
          _currentValue = hw;
          return _currentValue;
        }
        if (prev != null) {
          final crossedUp = prev < _currentValue && hw >= _currentValue;
          final crossedDown = prev > _currentValue && hw <= _currentValue;
          if (crossedUp || crossedDown) {
            _isPickedUp = true;
            _currentValue = hw;
            return _currentValue;
          }
        }
        return _currentValue;
      case TakeoverMode.valueScaling:
        final prev = _lastHardwareValue;
        _lastHardwareValue = hw;
        if (prev == null) {
          return _currentValue;
        }
        final deltaHw = hw - prev;
        if (deltaHw > 0.0 && prev < 1.0) {
          final scale = (1.0 - _currentValue) / (1.0 - prev);
          _currentValue = (_currentValue + deltaHw * scale).clamp(0.0, 1.0);
        } else if (deltaHw < 0.0 && prev > 0.0) {
          final scale = _currentValue / prev;
          _currentValue = (_currentValue + deltaHw * scale).clamp(0.0, 1.0);
        }
        return _currentValue;
    }
  }
}

/// Cursor-Anchored 2D Exponential Zoom & Panning Physics Controller (`Track Group AI.1`).
class ViewportZoomController extends ChangeNotifier {
  ViewportZoomController({
    double initialScrollBeat = 0.0,
    double initialPixelsPerBeat = 80.0,
    double initialLaneHeight = 84.0,
  }) : _scrollBeat = initialScrollBeat,
       _pixelsPerBeat = initialPixelsPerBeat,
       _laneHeight = initialLaneHeight;

  static const double minPixelsPerBeat = 4.0;
  static const double maxPixelsPerBeat = 4096.0;
  static const double minLaneHeight = 28.0;
  static const double maxLaneHeight = 320.0;

  /// 5 fast zoom memory presets (`Alt+1 .. Alt+5`).
  static const List<double> zoomPresetPixelsPerBeat = <double>[
    8.0,
    32.0,
    128.0,
    512.0,
    4096.0,
  ];

  double _scrollBeat;
  double _pixelsPerBeat;
  double _laneHeight;
  double _waveformGainZoom = 1.0;

  double get scrollBeat => _scrollBeat;
  double get pixelsPerBeat => _pixelsPerBeat;
  double get laneHeight => _laneHeight;
  double get waveformGainZoom => _waveformGainZoom;

  /// Converts a viewport pixel X coordinate [pixelX] into its exact musical beat.
  double beatAtPixel(double pixelX) => _scrollBeat + (pixelX / _pixelsPerBeat);

  /// Converts a musical beat [beat] into its viewport pixel X coordinate.
  double pixelAtBeat(double beat) => (beat - _scrollBeat) * _pixelsPerBeat;

  /// Applies exponential horizontal zoom by factor [scaleFactor] while keeping the musical
  /// beat underneath [cursorPixelX] 100% stationary on screen.
  void zoomHorizontalAtCursor({
    required double cursorPixelX,
    required double scaleFactor,
  }) {
    final anchorBeat = beatAtPixel(cursorPixelX);
    final newPpb = (_pixelsPerBeat * scaleFactor).clamp(
      minPixelsPerBeat,
      maxPixelsPerBeat,
    );
    _pixelsPerBeat = newPpb;
    _scrollBeat = math.max(0.0, anchorBeat - (cursorPixelX / _pixelsPerBeat));
    notifyListeners();
  }

  /// Recalls one of the 5 zoom presets (`0..4`) anchored at [cursorPixelX].
  void recallZoomPreset(int presetIndex, {double cursorPixelX = 0.0}) {
    final idx = presetIndex.clamp(0, zoomPresetPixelsPerBeat.length - 1);
    final targetPpb = zoomPresetPixelsPerBeat[idx];
    zoomHorizontalAtCursor(
      cursorPixelX: cursorPixelX,
      scaleFactor: targetPpb / _pixelsPerBeat,
    );
  }

  /// Scales view so `[startBeat .. endBeat]` fills `95%` of [viewportWidth].
  void zoomToFitRange({
    required double startBeat,
    required double endBeat,
    required double viewportWidth,
  }) {
    final spanBeats = math.max(1.0, endBeat - startBeat);
    _pixelsPerBeat = ((viewportWidth * 0.95) / spanBeats).clamp(
      minPixelsPerBeat,
      maxPixelsPerBeat,
    );
    _scrollBeat = math.max(0.0, startBeat);
    notifyListeners();
  }

  void setWaveformGainZoom(double factor) {
    _waveformGainZoom = factor.clamp(1.0, 32.0);
    notifyListeners();
  }

  void setLaneHeight(double height) {
    _laneHeight = height.clamp(minLaneHeight, maxLaneHeight);
    notifyListeners();
  }
}
