part of 'tona_studio_controller.dart';

extension TonaStudioControllerTrackFreezeExt on TonaStudioController {
  bool isTrackFrozen(String trackId) {
    final clean = trackId.trim();
    if (clean.isEmpty) return false;
    return _sourceCode.contains('// @freeze_decl $clean:');
  }

  /// Renders [trackId] post-insert-FX / pre-channel-strip into a lossless 32-bit float IEEE WAV
  /// across the full `song { }` arrangement (plus reverb/delay tail) and freezes it in a single
  /// authoritative Rust pass on both Native FFI and Web WASM (`M40.2`).
  ///
  /// Returns `true` on success, or `false` leaving `_sourceCode` untouched on render failure.
  Future<bool> freezeTrack(String trackId) async {
    final clean = trackId.trim();
    if (clean.isEmpty || isTrackFrozen(clean)) return false;
    _errorMessage = null;
    final payload = <String, Object?>{
      'event_kind': 'freeze_track',
      'track_id': clean,
    };
    if (webBridge != null && !bridge.isNativeFfiBound) {
      final wb = webBridge!;
      final eventPayload = recordAndForwardStudioEvent(payload);
      final seq = ++_clientMutationSeq;
      final tracked = _beginInFlightBridgeMutation();
      try {
        final resp = await wb.executeCommand(<String, Object?>{
          'cmd': 'dispatch_studio_event',
          'event': eventPayload,
        });
        if (_isDisposed) return false;
        if (seq >= _acknowledgedMutationSeq) {
          _acknowledgedMutationSeq = seq;
          _applyBridgeResponse(
            TonaStudioController._normalizeBridgeResponse(resp),
          );
        }
      } on Object catch (err) {
        if (!_isDisposed) {
          _errorMessage = 'Freeze failed for track "$clean": $err';
          debugPrint('[TonaStudioController] $_errorMessage');
          notifyStudioChanged();
        } else {
          debugPrint(
            '[TonaStudioController] Freeze failed after dispose for track "$clean": $err',
          );
        }
        return false;
      } finally {
        _endInFlightBridgeMutation(tracked);
      }
    } else {
      dispatchStudioEvent(payload);
    }
    if (_isDisposed) return false;
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
    return isTrackFrozen(clean);
  }

  /// Restores a frozen track in a single authoritative Rust pass (purging its retired frozen stem
  /// from runtime sample bank and CAS storage) and returns the retired WAV path (`M40.2`).
  String? unfreezeTrack(String trackId) {
    final clean = trackId.trim();
    if (clean.isEmpty || !isTrackFrozen(clean)) return null;
    final retiredWavPath =
        clipsForTrack(clean)
            .map((c) => c.samplePath?.trim())
            .whereType<String>()
            .where((p) => p.isNotEmpty)
            .firstOrNull;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'unfreeze_track',
      'track_id': clean,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
    return isTrackFrozen(clean) ? null : retiredWavPath;
  }

  /// Parses mid-song `meter <bar>: <num>/<den>` changes from `song { }`.
  List<({int bar, int numerator, int denominator})> get songMeterChanges =>
      _parseSongMeterChangesLocal();
}
