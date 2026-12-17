import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

import '../models/studio_models.dart';
import '../protocol/studio_protocol.g.dart';
import '../store/studio_store.dart';
import 'view_model_types.dart';

/// Focused ViewModel for Track Strips, Mixer Faders, Panning, Mute/Solo & Bus Routing (`Track MC.6`).
class MixerViewModel extends ChangeNotifier {
  MixerViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
  });

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;

  final Map<String, ArrangementTrackStrip> _trackMixOverrides =
      <String, ArrangementTrackStrip>{};
  final Map<String, Color> _trackColorOverrides = <String, Color>{};
  final Map<String, bool> _explicitSoloStates = <String, bool>{};
  final Map<String, Map<String, dynamic>> _explicitMetadataMixStates =
      <String, Map<String, dynamic>>{};
  final Map<String, double> _returnVolumeDbById = <String, double>{
    'send_1': 0.0,
    'send_2': 0.0,
  };
  final Map<String, double> _returnPanById = <String, double>{
    'send_1': 0.0,
    'send_2': 0.0,
  };
  final Map<String, bool> _returnMutedById = <String, bool>{
    'send_1': false,
    'send_2': false,
  };
  final List<String> _declaredBuses = <String>[];
  final Map<String, String> _trackBusTargetById = <String, String>{};
  final Map<String, bool> _trackPhaseInvertById = <String, bool>{};
  final Map<String, double> _trackStereoWidthById = <String, double>{};
  final Set<String> _preFaderSendKeys = <String>{};
  String _lastSyncedSourceCode = '';
  final Map<int, int> _multiTouchPointerMap = <int, int>{};

  /// Returns `true` when [id] is an internal send/return bus (`send_0`, `send_1`, `send_2`, `return_*`)
  /// that belongs in the Return section rather than regular instrument channel strips.
  static bool isInternalReturnBusId(String id) {
    final low = id.trim().toLowerCase();
    return low.startsWith('send_') ||
        low.startsWith('return_') ||
        low == 'reverb_bus' ||
        low == 'delay_bus' ||
        low == 'fx_return';
  }

  bool isInternalReturnBus(String id) => isInternalReturnBusId(id);

  /// Resolves the canonical return bus node ID (`send_1` for Return A, `send_2` for Return B).
  String resolveReturnBusId(String busKey, {TonaDocumentLens? lens}) {
    final low = busKey.trim().toLowerCase();
    final hasSend0 =
        _trackMixOverrides.containsKey('send_0') ||
        (lens?.instruments.any(
              (i) => i.instrumentId.toLowerCase() == 'send_0',
            ) ??
            false) ||
        _lastSyncedSourceCode.contains('send_0');
    final hasSend1 =
        _trackMixOverrides.containsKey('send_1') ||
        (lens?.instruments.any(
              (i) => i.instrumentId.toLowerCase() == 'send_1',
            ) ??
            false) ||
        _lastSyncedSourceCode.contains('send_1');
    final hasSend2 =
        _trackMixOverrides.containsKey('send_2') ||
        (lens?.instruments.any(
              (i) => i.instrumentId.toLowerCase() == 'send_2',
            ) ??
            false) ||
        _lastSyncedSourceCode.contains('send_2');
    if (low == 'a' || low == '0' || low == 'return_a') {
      if (hasSend1) return 'send_1';
      if (hasSend0) return 'send_0';
      return 'send_1';
    }
    if (hasSend2) return 'send_2';
    if (hasSend0 && hasSend1) return 'send_1';
    return 'send_2';
  }

  List<String> get declaredBuses => List<String>.unmodifiable(_declaredBuses);
  String? trackBusTarget(String trackId) => _trackBusTargetById[trackId];
  bool isTrackPhaseInverted(String trackId) =>
      _trackPhaseInvertById[trackId] ?? false;
  double trackStereoWidth(String trackId) =>
      _trackStereoWidthById[trackId] ?? 1.0;
  bool isSendPreFader(String trackId, int sendIndex) {
    final busId = resolveReturnBusId(sendIndex == 0 ? 'a' : 'b');
    return _preFaderSendKeys.contains('$trackId:$busId') ||
        _preFaderSendKeys.contains('$trackId:send_${sendIndex + 1}');
  }

  bool hasExplicitReturnVolume(String busId) =>
      _returnVolumeDbById.containsKey(busId);
  double returnVolumeDb(String busId) => _returnVolumeDbById[busId] ?? 0.0;
  double returnPan(String busId) => _returnPanById[busId] ?? 0.0;
  bool isReturnMuted(String busId) => _returnMutedById[busId] ?? false;

  bool isTrackExplicitlySoloed(String trackId) {
    final low = trackId.trim().toLowerCase();
    for (final entry in _trackMixOverrides.entries) {
      if (entry.key.trim().toLowerCase() == low) return entry.value.isSoloed;
    }
    for (final entry in _explicitSoloStates.entries) {
      if (entry.key.trim().toLowerCase() == low) return entry.value;
    }
    return false;
  }

  bool isTrackExplicitlyMuted(String trackId) {
    final low = trackId.trim().toLowerCase();
    for (final entry in _returnMutedById.entries) {
      if (entry.key.trim().toLowerCase() == low && entry.value) return true;
    }
    for (final entry in _trackMixOverrides.entries) {
      if (entry.key.trim().toLowerCase() == low) return entry.value.isMuted;
    }
    return false;
  }

  bool get hasAnySoloedOverride =>
      _trackMixOverrides.values.any((ArrangementTrackStrip s) => s.isSoloed) ||
      _explicitSoloStates.values.any((bool v) => v);

  /// Prunes deleted or dissolved track/folder IDs from local solo/mix/color overrides so
  /// ungrouping or deleting a soloed folder bus never leaves a permanent ghost solo active.
  void pruneStaleTrackStates(Set<String> validTrackIdsLower) {
    final declaredLow = <String>{
      for (final b in _declaredBuses) b.trim().toLowerCase(),
    };
    bool shouldKeep(String rawId) {
      final low = rawId.trim().toLowerCase();
      if (low.isEmpty) return false;
      return low == 'master' ||
          low == 'out' ||
          isInternalReturnBusId(low) ||
          declaredLow.contains(low) ||
          validTrackIdsLower.contains(low);
    }

    bool changed = false;
    final prevSoloLen = _explicitSoloStates.length;
    final prevMixLen = _trackMixOverrides.length;
    _explicitSoloStates.removeWhere((String k, _) => !shouldKeep(k));
    _trackMixOverrides.removeWhere((String k, _) => !shouldKeep(k));
    _trackColorOverrides.removeWhere((String k, _) => !shouldKeep(k));
    _explicitMetadataMixStates.removeWhere((String k, _) => !shouldKeep(k));
    if (_explicitSoloStates.length != prevSoloLen ||
        _trackMixOverrides.length != prevMixLen) {
      changed = true;
    }
    if (changed) {
      notifyListeners();
    }
  }

  void updateReturnVolumeLive(String busId, double volumeDb) {
    _returnVolumeDbById[busId] = volumeDb.clamp(-60.0, 12.0);
  }

  void updateReturnVolume(String busId, double volumeDb) {
    final clamped = volumeDb.clamp(-60.0, 12.0);
    _returnVolumeDbById[busId] = clamped;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_mix',
      'track_id': busId,
      'volume_db': clamped,
    });
    notifyListeners();
  }

  void updateReturnPan(String busId, double pan) {
    final clamped = pan.clamp(-1.0, 1.0);
    _returnPanById[busId] = clamped;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_mix',
      'track_id': busId,
      'pan': clamped,
    });
    notifyListeners();
  }

  void toggleReturnMute(String busId) {
    final nextMuted = !(_returnMutedById[busId] ?? false);
    _returnMutedById[busId] = nextMuted;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'toggle_track_mute',
      'track_id': busId,
      'muted': nextMuted,
    });
    notifyListeners();
  }

  void routeTrackToBus(String trackId, String? busName) {
    final cleanBus = busName?.trim();
    if (cleanBus == null ||
        cleanBus.isEmpty ||
        cleanBus.toLowerCase() == 'master' ||
        cleanBus.toLowerCase() == 'out') {
      _trackBusTargetById.remove(trackId);
      dispatchCommand(<String, dynamic>{
        'cmd': 'route_track_to_bus',
        'track_id': trackId,
        'new_name': 'master',
      });
    } else {
      if (!_declaredBuses.contains(cleanBus)) {
        _declaredBuses.add(cleanBus);
      }
      _trackBusTargetById[trackId] = cleanBus;
      dispatchCommand(<String, dynamic>{
        'cmd': 'route_track_to_bus',
        'track_id': trackId,
        'new_name': cleanBus,
      });
    }
    notifyListeners();
  }

  void toggleTrackPhaseInvert(String trackId) {
    final next = !(_trackPhaseInvertById[trackId] ?? false);
    _trackPhaseInvertById[trackId] = next;
    dispatchCommand(<String, dynamic>{
      'cmd': 'set_track_phase_invert',
      'track_id': trackId,
      'event': <String, dynamic>{'inverted': next},
    });
    notifyListeners();
  }

  void updateTrackStereoWidthLive(String trackId, double width) {
    _trackStereoWidthById[trackId] = width.clamp(0.0, 2.0);
  }

  void updateTrackStereoWidth(String trackId, double width) {
    final clamped = width.clamp(0.0, 2.0);
    _trackStereoWidthById[trackId] = clamped;
    dispatchCommand(<String, dynamic>{
      'cmd': 'set_track_stereo_width',
      'track_id': trackId,
      'new_value': clamped,
    });
    notifyListeners();
  }

  void toggleSendPreFader(String trackId, int sendIndex) {
    final busId = resolveReturnBusId(sendIndex == 0 ? 'a' : 'b');
    final key = '$trackId:$busId';
    final next = !_preFaderSendKeys.contains(key);
    if (next) {
      _preFaderSendKeys.add(key);
    } else {
      _preFaderSendKeys.remove(key);
    }
    dispatchCommand(<String, dynamic>{
      'cmd': 'set_track_send_pre_fader',
      'track_id': trackId,
      'target_id': busId,
      'event': <String, dynamic>{'send_bus': busId, 'pre_fader': next},
    });
    notifyListeners();
  }

  static const List<Color> kSemanticTrackPalette = <Color>[
    Color(0xFF22D3EE), // Luminous Cyan
    Color(0xFFFF8A5B), // Warm Sunset Peach-Coral
    Color(0xFFFB7185), // Warm Coral Rose
    Color(0xFFA78BFA), // Luminous Lavender-Violet
    Color(0xFF34D399), // Fresh Emerald Mint
    Color(0xFFF472B6), // Bright Berry Pink
    Color(0xFF38BDF8), // Clear Sky Blue
    Color(0xFFE879F9), // Luminous Orchid
  ];

  double _masterVolumeDb = 0.0;
  bool _inPlaceMixerVisible = false;
  bool _horizontalMixerDockMode = false;

  Map<String, ArrangementTrackStrip> get trackMixOverrides =>
      Map<String, ArrangementTrackStrip>.unmodifiable(_trackMixOverrides);

  double get masterVolumeDb => _masterVolumeDb;
  bool get inPlaceMixerVisible => _inPlaceMixerVisible;
  bool get horizontalMixerDockMode => _horizontalMixerDockMode;

  void setInPlaceMixerVisible(bool visible) {
    if (_inPlaceMixerVisible == visible) return;
    _inPlaceMixerVisible = visible;
    notifyListeners();
  }

  void toggleInPlaceMixer() {
    _inPlaceMixerVisible = !_inPlaceMixerVisible;
    notifyListeners();
  }

  void setHorizontalMixerDockMode(bool enabled) {
    _horizontalMixerDockMode = enabled;
    notifyListeners();
  }

  void toggleHorizontalMixerDockMode() {
    _horizontalMixerDockMode = !_horizontalMixerDockMode;
    notifyListeners();
  }

  void setMasterVolumeDbLive(double volumeDb) {
    _masterVolumeDb = volumeDb.clamp(-60.0, 12.0);
  }

  void setMasterVolumeDb(double volumeDb) {
    _masterVolumeDb = volumeDb.clamp(-60.0, 12.0);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_mix',
      'track_id': 'master',
      'volume_db': _masterVolumeDb,
    });
    notifyListeners();
  }

  /// Synchronizes track mixer strips and master volume from `.tona` `mix { }` rows and Rust metadata.
  void syncFromScriptAndMetadata({
    required TonaDocumentLens lens,
    required String sourceCode,
    Map<String, dynamic>? metadata,
  }) {
    final rawMixStates = metadata?['track_mix_states'];
    if (sourceCode != _lastSyncedSourceCode && rawMixStates is! Map) {
      _explicitMetadataMixStates.clear();
    }
    _lastSyncedSourceCode = sourceCode;

    final parsedRows = MixRowLens.extractFromScript(sourceCode);
    final rowsByTarget = <String, MixRowLens>{
      for (final r in lens.mixRows) r.target: r,
      for (final r in parsedRows) r.target: r,
    };

    final masterRow = rowsByTarget['master'] ?? rowsByTarget['Master'];
    if (masterRow != null && masterRow.gainDb != null) {
      _masterVolumeDb = masterRow.gainDb!.clamp(-60.0, 12.0);
    }

    if (rawMixStates is Map) {
      for (final entry in rawMixStates.entries) {
        final tid = entry.key.toString();
        final st = entry.value;
        if (st is Map) {
          if (tid.toLowerCase() == 'master') {
            final vol = (st['volume_db'] as num?)?.toDouble();
            if (vol != null) _masterVolumeDb = vol.clamp(-60.0, 12.0);
            continue;
          }
          _explicitMetadataMixStates[tid] = Map<String, dynamic>.from(st);
          final rawSolo = st['soloed'] as bool?;
          if (rawSolo != null) {
            _explicitSoloStates[tid] = rawSolo;
          }
          final existing = _trackMixOverrides[tid] ?? _createDefaultStrip(tid);
          final rawBus = st['output_bus'];
          final resolvedBus =
              rawBus is String
                  ? (HardwareOutputBus.values
                          .where(
                            (b) =>
                                b.name.toLowerCase() == rawBus.toLowerCase() ||
                                b.label.toLowerCase() == rawBus.toLowerCase() ||
                                b.tonaBusToken.toLowerCase() ==
                                    rawBus.toLowerCase(),
                          )
                          .firstOrNull ??
                      existing.outputBus)
                  : existing.outputBus;
          _trackMixOverrides[tid] = existing.copyWith(
            volumeDb: ((st['volume_db'] as num?)?.toDouble() ??
                    existing.volumeDb)
                .clamp(-60.0, 12.0),
            pan: ((st['pan'] as num?)?.toDouble() ?? existing.pan).clamp(
              -1.0,
              1.0,
            ),
            isMuted: (st['muted'] as bool?) ?? existing.isMuted,
            isSoloed: rawSolo ?? _explicitSoloStates[tid] ?? existing.isSoloed,
            isArmed: (st['armed'] as bool?) ?? existing.isArmed,
            sendADb: (((st[SendBusSlot.sendA.levelDbParam] as num?)
                        ?.toDouble()) ??
                    existing.sendADb)
                .clamp(
                  StudioParamBounds.muteFloorDb,
                  StudioParamBounds.maxFaderDb,
                ),
            sendBDb: (((st[SendBusSlot.sendB.levelDbParam] as num?)
                        ?.toDouble()) ??
                    existing.sendBDb)
                .clamp(
                  StudioParamBounds.muteFloorDb,
                  StudioParamBounds.maxFaderDb,
                ),
            outputBus: resolvedBus,
          );
        }
      }
    }

    for (final entry in rowsByTarget.entries) {
      final tid = entry.key;
      if (tid.toLowerCase() == 'master') continue;
      final row = entry.value;
      if (isInternalReturnBusId(tid)) {
        if (row.gainDb != null) {
          _returnVolumeDbById[tid] = row.gainDb!.clamp(-60.0, 12.0);
        }
        if (row.pan != null) {
          _returnPanById[tid] = row.pan!.clamp(-1.0, 1.0);
        }
        _returnMutedById[tid] = row.isMuted;
      }
      final rawSt = rawMixStates is Map ? rawMixStates[tid] : null;
      final stMap = rawSt is Map ? rawSt : _explicitMetadataMixStates[tid];
      final existing = _trackMixOverrides[tid] ?? _createDefaultStrip(tid);
      _trackMixOverrides[tid] = existing.copyWith(
        volumeDb: (stMap != null && stMap['volume_db'] is num
                ? (stMap['volume_db'] as num).toDouble()
                : (row.gainDb ?? existing.volumeDb))
            .clamp(-60.0, 12.0),
        pan: (stMap != null && stMap['pan'] is num
                ? (stMap['pan'] as num).toDouble()
                : (row.pan ?? existing.pan))
            .clamp(-1.0, 1.0),
        isMuted:
            stMap != null && stMap['muted'] is bool
                ? stMap['muted'] as bool
                : row.isMuted,
        isSoloed: _explicitSoloStates[tid] ?? row.isSoloed,
        sendADb: row.sendADb ?? existing.sendADb,
        sendBDb: row.sendBDb ?? existing.sendBDb,
      );
    }
    _syncExtendedMixMetadataFromSource(sourceCode);
    notifyListeners();
  }

  void syncExtendedMixMetadataFromSource(String sourceCode) {
    _syncExtendedMixMetadataFromSource(sourceCode);
  }

  static bool _isIdentChar(int cu) =>
      (cu >= 0x41 && cu <= 0x5A) ||
      (cu >= 0x61 && cu <= 0x7A) ||
      (cu >= 0x30 && cu <= 0x39) ||
      cu == 0x5F;

  static bool _isValidIdent(String s) {
    if (s.isEmpty) return false;
    final first = s.codeUnitAt(0);
    if (first >= 0x30 && first <= 0x39) return false;
    for (int i = 0; i < s.length; i++) {
      if (!_isIdentChar(s.codeUnitAt(i))) return false;
    }
    return true;
  }

  void _syncExtendedMixMetadataFromSource(String sourceCode) {
    _declaredBuses.clear();
    _trackBusTargetById.clear();
    _trackPhaseInvertById.clear();
    _trackStereoWidthById.clear();
    _preFaderSendKeys.clear();
    final lines = sourceCode.split('\n');
    for (int lineIdx = 0; lineIdx < lines.length; lineIdx++) {
      final rawLine = lines[lineIdx];
      final line = rawLine.trim();
      if (line.startsWith('// @mix ')) {
        final parts = line.substring(8).trim().split(' ');
        final trackId = parts.isNotEmpty ? parts.first.trim() : '';
        if (trackId.isEmpty) continue;
        for (int i = 1; i < parts.length; i++) {
          final tok = parts[i].trim();
          if (tok.startsWith('invert_phase=')) {
            final flag = tok.substring('invert_phase='.length).toLowerCase();
            _trackPhaseInvertById[trackId] = flag == 'true' || flag == '1';
          } else if (tok.startsWith('pre_fader:')) {
            final rest = tok.substring('pre_fader:'.length);
            final eqIdx = rest.indexOf('=');
            if (eqIdx > 0) {
              final bus = rest.substring(0, eqIdx).trim();
              final flag = rest.substring(eqIdx + 1).trim().toLowerCase();
              if (flag == 'true' || flag == '1') {
                _preFaderSendKeys.add('$trackId:$bus');
              }
            }
          }
        }
        continue;
      }
      if (line.startsWith('//') || line.isEmpty) continue;
      final commentPos = rawLine.indexOf('//');
      final codeLine =
          (commentPos >= 0 ? rawLine.substring(0, commentPos) : rawLine).trim();
      if (codeLine.isEmpty) continue;
      final body =
          codeLine.startsWith('let ')
              ? codeLine.substring(4).trimLeft()
              : codeLine;
      final eqIdx = body.indexOf('=');
      if (eqIdx > 0 && !body.substring(eqIdx).startsWith('==')) {
        final lhs = body.substring(0, eqIdx).trim();
        final rhs = body.substring(eqIdx + 1).trimLeft();
        int scanIdx = lineIdx;
        if (_isValidIdent(lhs) && rhs.startsWith('Bus(')) {
          if (!_declaredBuses.contains(lhs)) _declaredBuses.add(lhs);
          final argsBuf = StringBuffer();
          int depth = 1;
          String rest = rhs.substring(4);
          while (depth > 0) {
            for (int c = 0; c < rest.length; c++) {
              final cu = rest.codeUnitAt(c);
              if (cu == 0x28) {
                depth++;
                argsBuf.writeCharCode(cu);
              } else if (cu == 0x29) {
                depth--;
                if (depth == 0) break;
                argsBuf.writeCharCode(cu);
              } else {
                argsBuf.writeCharCode(cu);
              }
            }
            if (depth == 0) break;
            scanIdx++;
            if (scanIdx >= lines.length) break;
            final nextRaw = lines[scanIdx];
            final nextComment = nextRaw.indexOf('//');
            rest =
                nextComment >= 0 ? nextRaw.substring(0, nextComment) : nextRaw;
            argsBuf.write(' ');
          }
          if (depth == 0) {
            for (final rawMember in argsBuf.toString().split(',')) {
              final m = rawMember.trim();
              if (!m.contains(':') && _isValidIdent(m)) {
                _trackBusTargetById[m] = lhs;
              }
            }
          }
        }
        if (_isValidIdent(lhs)) {
          final widthChainSrc =
              scanIdx > lineIdx && scanIdx < lines.length
                  ? '$rhs ${lines[scanIdx]}'
                  : rhs;
          final wIdx = widthChainSrc.indexOf('.width(');
          if (wIdx >= 0) {
            final closeW = widthChainSrc.indexOf(')', wIdx + 7);
            if (closeW > wIdx + 7) {
              final inside = widthChainSrc.substring(wIdx + 7, closeW).trim();
              final valToken =
                  inside.contains(':')
                      ? inside.substring(inside.indexOf(':') + 1).trim()
                      : inside;
              final parsed = double.tryParse(valToken);
              if (parsed != null && parsed.isFinite) {
                _trackStereoWidthById[lhs] = parsed.clamp(0.0, 2.0);
              }
            }
          }
        }
        if (scanIdx > lineIdx) {
          lineIdx = scanIdx;
        }
      }
    }
  }

  static Color? _parseHexColor(String? rawHex) {
    if (rawHex == null || rawHex.isEmpty) return null;
    final clean = rawHex.trim().replaceFirst('#', '').toUpperCase();
    if (clean == '8E7CC3' ||
        clean == 'FF8E7CC3' ||
        clean == 'D49B54' ||
        clean == 'FFD49B54') {
      return null;
    }
    if (clean.length == 6) {
      final parsed = int.tryParse('FF$clean', radix: 16);
      if (parsed != null) return Color(parsed);
    } else if (clean.length == 8) {
      final parsed = int.tryParse(clean, radix: 16);
      if (parsed != null) return Color(parsed);
    }
    return null;
  }

  static Color? _matchSemanticRoleColor(String token) {
    final lower = token.toLowerCase();
    if (lower.contains('sub') ||
        lower.contains('bass') ||
        lower.contains('808')) {
      return const Color(0xFF22D3EE);
    }
    if (lower.contains('kick') || lower.contains('bd')) {
      return const Color(0xFFFB7185);
    }
    if (lower.contains('snare') ||
        lower.contains('rim') ||
        lower.contains('sd')) {
      return const Color(0xFFA78BFA);
    }
    if (lower.contains('hat') ||
        lower.contains('cymbal') ||
        lower.contains('ride') ||
        lower.contains('hh')) {
      return const Color(0xFF34D399);
    }
    final isClapPlugin =
        lower.contains('tonarack_clap') ||
        lower.contains('clap_plugin') ||
        lower.contains('clapplugin') ||
        lower.contains('.clap') ||
        token == 'Clap';
    if (isClapPlugin) {
      return const Color(0xFFFF8A5B);
    }
    if ((lower.contains('clap') && !isClapPlugin) ||
        lower.contains('perc') ||
        lower.contains('shaker') ||
        lower.contains('cp')) {
      return const Color(0xFFF472B6);
    }
    if (lower.contains('pad') ||
        lower.contains('chord') ||
        lower.contains('keys') ||
        lower.contains('tine') ||
        lower.contains('piano')) {
      return const Color(0xFF38BDF8);
    }
    if (lower.contains('lead') || lower.contains('arp')) {
      return const Color(0xFFFF8A5B);
    }
    return null;
  }

  /// Resolves a distinct semantic or AST-driven color for [trackId] and [moduleType].
  Color resolveSemanticTrackColor(
    String trackId,
    String moduleType,
    int index,
  ) {
    final explicitOverride = _trackColorOverrides[trackId];
    if (explicitOverride != null) return explicitOverride;

    final byTrackName = _matchSemanticRoleColor(trackId);
    final byModuleType = _matchSemanticRoleColor(moduleType);

    final sliceTracks = store.tracksMixerSlice?.tracks;
    if (sliceTracks != null) {
      for (final entry in sliceTracks) {
        if (entry.name == trackId) {
          final parsed = _parseHexColor(entry.colorHex);
          if (parsed != null &&
              (entry.colorHex.toUpperCase() != '#38BDF8' ||
                  (byTrackName == null && byModuleType == null))) {
            return parsed;
          }
          break;
        }
      }
    }

    if (byTrackName != null) return byTrackName;
    if (byModuleType != null) return byModuleType;
    return kSemanticTrackPalette[index.abs() % kSemanticTrackPalette.length];
  }

  void updateTracksColorLocal(Iterable<String> trackIds, Color color) {
    bool changed = false;
    for (final rawId in trackIds) {
      final trackId = rawId.trim();
      if (trackId.isEmpty) continue;
      _trackColorOverrides[trackId] = color;
      final existing =
          _trackMixOverrides[trackId] ??
          _createDefaultStrip(trackId, color: color);
      _trackMixOverrides[trackId] = existing.copyWith(color: color);
      changed = true;
    }
    if (changed) {
      notifyListeners();
    }
  }

  void updateTrackColor(String trackId, Color color) {
    _trackColorOverrides[trackId] = color;
    final existing =
        _trackMixOverrides[trackId] ??
        _createDefaultStrip(trackId, color: color);
    _trackMixOverrides[trackId] = existing.copyWith(color: color);
    final hex =
        '#${(color.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0').toUpperCase()}';
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_color',
      'track_id': trackId,
      'color_hex': hex,
    });
    notifyListeners();
  }

  static ArrangementTrackStrip _createDefaultStrip(
    String trackId, {
    Color color = const Color(0xFF00E5FF),
  }) {
    return ArrangementTrackStrip(
      trackId: trackId,
      name: trackId,
      color: color,
      volumeDb: 0.0,
      pan: 0.0,
      isMuted: false,
      isSoloed: false,
      isArmed: false,
      sendADb: -60.0,
      sendBDb: -60.0,
      peakLevelL: 0.0,
      peakLevelR: 0.0,
      activePeerTouchHalo: null,
    );
  }

  void updateTrackVolumeLive(String trackId, double volumeDb) {
    final clamped = volumeDb.clamp(-60.0, 12.0);
    _explicitMetadataMixStates[trackId]?.remove('volume_db');
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    _trackMixOverrides[trackId] = existing.copyWith(volumeDb: clamped);
    // Do NOT call dispatchStudioEvent or notifyListeners() during live pointer drag!
    // AST persistence and listener notification occur once on pointer release via updateTrackVolume().
  }

  void updateTrackVolume(String trackId, double volumeDb) {
    final clamped = volumeDb.clamp(-60.0, 12.0);
    _explicitMetadataMixStates[trackId]?.remove('volume_db');
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    final updated = existing.copyWith(volumeDb: clamped);
    _trackMixOverrides[trackId] = updated;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_mix',
      'track_id': trackId,
      'volume_db': clamped,
    });
    _trackMixOverrides[trackId] = updated;
    notifyListeners();
  }

  void updateTrackSend(String trackId, int sendIndex, double levelDb) {
    final clamped = levelDb.clamp(
      StudioParamBounds.muteFloorDb,
      StudioParamBounds.maxFaderDb,
    );
    final slot = SendBusSlot.fromIndex(sendIndex) ?? SendBusSlot.sendA;
    _explicitMetadataMixStates[trackId]?.remove(slot.levelDbParam);
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    _trackMixOverrides[trackId] = switch (slot) {
      SendBusSlot.sendA => existing.copyWith(sendADb: clamped),
      SendBusSlot.sendB => existing.copyWith(sendBDb: clamped),
    };
    notifyListeners();
  }

  void updateTrackPanLive(String trackId, double pan) {
    final clamped = pan.clamp(-1.0, 1.0);
    _explicitMetadataMixStates[trackId]?.remove('pan');
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    _trackMixOverrides[trackId] = existing.copyWith(pan: clamped);
  }

  void updateTrackPan(String trackId, double pan) {
    final clamped = pan.clamp(-1.0, 1.0);
    _explicitMetadataMixStates[trackId]?.remove('pan');
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    final updated = existing.copyWith(pan: clamped);
    _trackMixOverrides[trackId] = updated;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_mix',
      'track_id': trackId,
      'pan': clamped,
    });
    _trackMixOverrides[trackId] = updated;
    notifyListeners();
  }

  void toggleTrackMute(String trackId) {
    _explicitMetadataMixStates[trackId]?.remove('muted');
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    final newMute = !existing.isMuted;
    final updated = existing.copyWith(isMuted: newMute);
    _trackMixOverrides[trackId] = updated;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'toggle_track_mute',
      'track_id': trackId,
      'muted': newMute,
    });
    _trackMixOverrides[trackId] = updated;
    notifyListeners();
  }

  void toggleTrackSolo(String trackId) {
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    final newSolo = !existing.isSoloed;
    _explicitSoloStates[trackId] = newSolo;
    final updated = existing.copyWith(isSoloed: newSolo);
    _trackMixOverrides[trackId] = updated;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'toggle_track_solo',
      'track_id': trackId,
      'soloed': newSolo,
    });
    _trackMixOverrides[trackId] = updated;
    notifyListeners();
  }

  /// Clears local mute state across all muted track overrides and returns their track IDs.
  List<String> clearAllMutesLocal() {
    final cleared = <String>[];
    for (final meta in _explicitMetadataMixStates.values) {
      meta.remove('muted');
    }
    for (final entry in _trackMixOverrides.entries.toList()) {
      if (entry.value.isMuted) {
        _trackMixOverrides[entry.key] = entry.value.copyWith(isMuted: false);
        cleared.add(entry.key);
      }
    }
    if (cleared.isNotEmpty) {
      notifyListeners();
    }
    return cleared;
  }

  /// Clears solo state across every soloed track and returns their track IDs.
  List<String> clearAllSolos() {
    final soloedIds = <String>{
      for (final entry in _trackMixOverrides.entries)
        if (entry.value.isSoloed) entry.key,
      for (final entry in _explicitSoloStates.entries)
        if (entry.value) entry.key,
    };
    if (soloedIds.isEmpty) return const <String>[];
    for (final trackId in soloedIds) {
      _explicitSoloStates[trackId] = false;
      final existing =
          _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
      final updated = existing.copyWith(isSoloed: false);
      _trackMixOverrides[trackId] = updated;
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'toggle_track_solo',
        'track_id': trackId,
        'soloed': false,
      });
      _trackMixOverrides[trackId] = updated;
    }
    notifyListeners();
    return soloedIds.toList(growable: false);
  }

  void toggleTrackArm(String trackId) {
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    final newArmed = !existing.isArmed;
    final updated = existing.copyWith(isArmed: newArmed);
    _trackMixOverrides[trackId] = updated;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'toggle_track_arm',
      'track_id': trackId,
      'armed': newArmed,
    });
    _trackMixOverrides[trackId] = updated;
    notifyListeners();
  }

  void updateTrackOutputBus(String trackId, HardwareOutputBus bus) {
    final existing =
        _trackMixOverrides[trackId] ?? _createDefaultStrip(trackId);
    final updated = existing.copyWith(outputBus: bus);
    _trackMixOverrides[trackId] = updated;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_mix',
      'track_id': trackId,
      'output_bus': bus.name,
    });
    _trackMixOverrides[trackId] = updated;
    notifyListeners();
  }

  void applyMultiTouchFaderDelta(
    int pointerId,
    int trackIdx,
    double newGainDb, {
    required List<ArrangementTrackStrip> trackStrips,
  }) {
    if (trackIdx < 0 || trackIdx >= trackStrips.length) return;
    _multiTouchPointerMap[pointerId] = trackIdx;
    final trackId = trackStrips[trackIdx].trackId;
    updateTrackVolume(trackId, newGainDb);
  }

  List<ArrangementTrackStrip> deriveTrackStrips(TonaDocumentLens lens) {
    final strips = <ArrangementTrackStrip>[];
    for (int i = 0; i < lens.instruments.length; i++) {
      final inst = lens.instruments[i];
      if (isInternalReturnBusId(inst.instrumentId)) {
        continue;
      }
      final resolvedColor = resolveSemanticTrackColor(
        inst.instrumentId,
        inst.moduleType,
        i,
      );
      final override = _trackMixOverrides[inst.instrumentId];
      strips.add(
        override != null
            ? override.copyWith(color: resolvedColor)
            : _createDefaultStrip(inst.instrumentId, color: resolvedColor),
      );
    }
    return strips;
  }
}
