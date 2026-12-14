import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/input/keymap_controller.dart';
import '../../core/models/studio_collab_models.dart';
import '../../core/models/studio_preferences_models.dart'
    show StudioTextInputRegion;
import '../../core/protocol/studio_protocol.g.dart';
import '../preferences/studio_export_file_saver.dart';
import '../preferences/theme_manager.dart';
import 'arrangement_minimap.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'arrangement_minimap.dart'
    show
        MeterBarSpan,
        computeMeterAwareBarSpans,
        computeStartBeatForMeterBar,
        inferMeterSignatureFromBeatsPerBar,
        meterNumeratorDenominatorBeatsPerBar,
        parseMeterSignatureString,
        resolveMeterBarSpanAtBeat;
export 'automation_recording_engine.dart';

part 'review_comment_models_part.dart';
part 'timeline_ruler_and_markers_meter_part.dart';
part 'timeline_ruler_and_markers_painters_part.dart';
part 'timeline_ruler_and_markers_markers_part.dart';
part 'timeline_ruler_and_markers_menus_part.dart';

/// Extension providing cue marker and `.tona/comments.json` review comment manipulation on [TonaStudioController] (`M8.7`, `M8.9`).
extension TimelineRulerMarkerControllerExt on TonaStudioController {
  _ReviewCommentsStore get _commentsStore =>
      _reviewCommentsExpando[this] ??= _ReviewCommentsStore();

  List<ReviewCommentThread> get reviewCommentThreads =>
      List<ReviewCommentThread>.unmodifiable(_commentsStore.threads);
  String? get activeOpenCommentThreadId => _commentsStore.activeOpenThreadId;
  set activeOpenCommentThreadId(String? id) {
    _commentsStore.activeOpenThreadId = id;
    notifyStudioChanged();
  }

  ReviewCommentThread? get activeOpenCommentThread {
    final id = _commentsStore.activeOpenThreadId;
    if (id == null) return null;
    final thread = _commentsStore.threads.where((t) => t.id == id).firstOrNull;
    if (thread == null ||
        thread.isResolved ||
        thread.elementKind == 'timeline_bar') {
      return null;
    }
    return thread;
  }

  void openReviewCommentThread(String? id) => activeOpenCommentThreadId = id;

  void clearReviewComments() {
    _commentsStore.threads.clear();
    _commentsStore.activeOpenThreadId = null;
  }

  void setCommentsTonaProjectDir(String dirPath) {
    _commentsStore.projectDir = dirPath;
    loadCommentsFromTonaDir(dirPath);
  }

  void toggleLoopRegion() => toggleLoop();

  void _persistCommentsToDisk() {
    if (kIsWeb) return;
    final root = _commentsStore.projectDir ?? bridge.storageDirPath;
    if (root.isEmpty) return;
    try {
      final tonaDir = Directory('$root/.tona');
      tonaDir.createSync(recursive: true);
      final file = File('${tonaDir.path}/comments.json');
      final encoded = const JsonEncoder.withIndent(
        '  ',
      ).convert(_commentsStore.threads.map((t) => t.toJson()).toList());
      file.writeAsStringSync(encoded);
    } catch (e) {
      debugPrint(
        '[TimelineRulerMarkerControllerExt] _persistCommentsToDisk skipped: $e',
      );
    }
  }

  List<ReviewCommentThread> loadCommentsFromTonaDir([String? dirPath]) {
    if (kIsWeb) return reviewCommentThreads;
    final root = dirPath ?? _commentsStore.projectDir ?? bridge.storageDirPath;
    if (root.isEmpty) return reviewCommentThreads;
    try {
      final file = File('$root/.tona/comments.json');
      if (!file.existsSync()) return reviewCommentThreads;
      final decoded = jsonDecode(file.readAsStringSync());
      if (decoded is List<Object?>) {
        _commentsStore.threads
          ..clear()
          ..addAll(
            decoded.whereType<Map<String, Object?>>().map(
              ReviewCommentThread.fromJson,
            ),
          );
        notifyStudioChanged();
      }
    } catch (e) {
      debugPrint(
        '[TimelineRulerMarkerControllerExt] loadCommentsFromTonaDir skipped: $e',
      );
    }
    return reviewCommentThreads;
  }

  int? resolveScriptLineForUiElement({
    String? elementKind,
    String? trackId,
    String? deviceId,
    double? barBeat,
    int? explicitLine,
  }) {
    if (explicitLine != null && explicitLine >= 1) {
      return explicitLine;
    }
    final inst =
        trackId == null
            ? null
            : lens.instruments
                .where((i) => i.instrumentId == trackId)
                .firstOrNull;
    if (deviceId != null && trackId != null) {
      final fxLine =
          inst?.effects
              .where(
                (fx) =>
                    fx.effectId == deviceId ||
                    fx.moduleType.toLowerCase() == deviceId.toLowerCase(),
              )
              .firstOrNull
              ?.hopSpan
              .line;
      if (fxLine != null && fxLine >= 1) return fxLine;
      final chainLine =
          lens.deviceChains
              .where((c) => c.trackName == trackId)
              .firstOrNull
              ?.devices
              .where(
                (d) => d.methodName.toLowerCase() == deviceId.toLowerCase(),
              )
              .firstOrNull
              ?.span
              .line;
      if (chainLine != null && chainLine >= 1) return chainLine;
      if (inst != null && inst.declarationSpan.line >= 1) {
        return inst.declarationSpan.line;
      }
    }
    if (elementKind == 'pattern_header' && trackId != null) {
      final melLine =
          lens.melodicSequences
              .where((s) => s.instrumentId == trackId)
              .firstOrNull
              ?.arraySpan
              .line;
      if (melLine != null && melLine >= 1) return melLine;
      final drumLine =
          lens.drumPatterns
              .where((d) => d.instrumentId == trackId)
              .firstOrNull
              ?.callSpan
              .line;
      if (drumLine != null && drumLine >= 1) return drumLine;
      if (inst != null && inst.declarationSpan.line >= 1) {
        return inst.declarationSpan.line;
      }
    }
    if (elementKind == 'arrangement_clip' || barBeat != null) {
      final targetBeat = barBeat ?? 0.0;
      final sec =
          lens.sections
              .where(
                (s) =>
                    targetBeat >= s.startBeat &&
                    targetBeat < s.startBeat + s.durationBeats &&
                    (trackId == null || s.activeInstruments.contains(trackId)),
              )
              .firstOrNull ??
          lens.sections
              .where(
                (s) =>
                    targetBeat >= s.startBeat &&
                    targetBeat < s.startBeat + s.durationBeats,
              )
              .firstOrNull;
      if (sec != null && trackId != null && trackId != 'main') {
        final secClean = sec.name.replaceFirst('#', '').toLowerCase();
        final melLine =
            lens.melodicSequences
                .where(
                  (s) =>
                      s.instrumentId == trackId &&
                      s.sectionName.replaceFirst('#', '').toLowerCase() ==
                          secClean,
                )
                .firstOrNull
                ?.arraySpan
                .line;
        if (melLine != null && melLine >= 1) return melLine;
        final drumLine =
            lens.drumPatterns
                .where(
                  (d) =>
                      d.instrumentId == trackId &&
                      d.sectionName.replaceFirst('#', '').toLowerCase() ==
                          secClean,
                )
                .firstOrNull
                ?.callSpan
                .line;
        if (drumLine != null && drumLine >= 1) return drumLine;
        if (sec.statementSpan.line >= 1 && sourceCode.isNotEmpty) {
          final lines = sourceCode.split('\n');
          final startIdx = (sec.statementSpan.line - 1).clamp(0, lines.length);
          for (int i = startIdx; i < lines.length; i++) {
            final trimmed = lines[i].trimLeft();
            if (i > startIdx && trimmed.startsWith('}')) break;
            if (trimmed.startsWith(trackId) &&
                (trimmed.length == trackId.length ||
                    !_isIdentChar(trimmed.codeUnitAt(trackId.length)))) {
              return i + 1;
            }
          }
        }
      }
      if (sec != null && sec.statementSpan.line >= 1) {
        return sec.statementSpan.line;
      }
      if (inst != null && inst.declarationSpan.line >= 1) {
        return inst.declarationSpan.line;
      }
    }
    if (trackId != null) {
      if (inst != null && inst.declarationSpan.line >= 1) {
        return inst.declarationSpan.line;
      }
      if (sourceCode.isNotEmpty) {
        final lines = sourceCode.split('\n');
        for (int i = 0; i < lines.length; i++) {
          final trimmed = lines[i].trimLeft();
          if (deviceId != null &&
              trimmed.startsWith(trackId) &&
              trimmed.toLowerCase().contains(deviceId.toLowerCase())) {
            return i + 1;
          }
        }
        for (int i = 0; i < lines.length; i++) {
          final trimmed = lines[i].trimLeft();
          if (_lineDeclaresTrack(trimmed, trackId)) {
            return i + 1;
          }
        }
      }
    }
    return null;
  }

  static bool _isIdentChar(int cu) =>
      (cu >= 0x30 && cu <= 0x39) ||
      (cu >= 0x41 && cu <= 0x5A) ||
      (cu >= 0x61 && cu <= 0x7A) ||
      cu == 0x5F;

  static bool _lineDeclaresTrack(String trimmedLine, String trackId) {
    if (trackId.isEmpty) return false;
    var rest = trimmedLine;
    if (rest.startsWith('let ') || rest.startsWith('let\t')) {
      rest = rest.substring(4).trimLeft();
    } else if (rest.startsWith('synth ') || rest.startsWith('synth\t')) {
      rest = rest.substring(6).trimLeft();
    }
    if (!rest.startsWith(trackId)) return false;
    if (rest.length == trackId.length) return true;
    return !_isIdentChar(rest.codeUnitAt(trackId.length));
  }

  ReviewCommentThread pinElementComment({
    required String elementKind,
    required String elementId,
    required String message,
    int? line,
    String? filePath = 'main.tona',
    String? trackId,
    String? deviceId,
    double? barBeat,
    String? id,
    String? authorName,
  }) {
    final resolvedLine = resolveScriptLineForUiElement(
      elementKind: elementKind,
      trackId: trackId,
      deviceId: deviceId,
      barBeat: barBeat,
      explicitLine: line,
    );
    final cleanId =
        id ?? 'comment_${elementKind}_${elementId}_${++_commentsStore.seq}';
    final nowMs =
        DateTime.now().millisecondsSinceEpoch + (++_commentsStore.seq);
    final author = authorName ?? localDisplayName;
    final thread = ReviewCommentThread(
      id: cleanId,
      sessionHash: sessionHash,
      authorPeerId: localPeerId,
      authorName: author,
      authorColor: localColorHex,
      createdAtMs: nowMs,
      status: 'open',
      filePath: filePath ?? 'main.tona',
      line: resolvedLine,
      trackId: trackId,
      barBeat: barBeat,
      elementKind: elementKind,
      elementId: elementId,
      deviceId: deviceId,
      messages: <ReviewCommentMessage>[
        ReviewCommentMessage(
          id: '${cleanId}_msg0',
          authorPeerId: localPeerId,
          authorName: author,
          contentMarkdown: message,
          timestampMs: nowMs,
        ),
      ],
    );
    final existingIdx = _commentsStore.threads.indexWhere(
      (t) => t.id == cleanId,
    );
    if (existingIdx >= 0) {
      _commentsStore.threads[existingIdx] = thread;
    } else {
      _commentsStore.threads.add(thread);
    }
    final sentPinViaHelper = barBeat != null;
    if (sentPinViaHelper) {
      final double bpb = TimelineSubdivision.parseBeatsPerBar(
        transport.timeSignature,
      );
      createCommentPin(
        message,
        pinId: cleanId,
        trackId: trackId ?? 'main',
        startBeat: barBeat,
        endBeat: barBeat + bpb,
        broadcastOverWs: false,
      );
    }
    _persistCommentsToDisk();
    if (isWsSessionConnected) {
      collab.sendWsMessage(<String, Object?>{
        'type': 'create_comment_pin',
        'thread': thread.toJson(),
      });
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'pin_element_comment',
      'id': cleanId,
      'element_kind': elementKind,
      'element_id': elementId,
    });
    notifyStudioChanged();
    return thread;
  }

  /// Pins a review comment to a specific `.tona` file and 1-based line number in `.tona/comments.json`
  /// without ever modifying `.tona` source files (`M8.7`).
  ReviewCommentThread pinCodeLineComment({
    required String filePath,
    required int line,
    required String message,
    String? id,
    String? authorName,
  }) {
    final cleanId = id ?? 'comment_line_${line}_${++_commentsStore.seq}';
    return pinElementComment(
      elementKind: 'code_line',
      elementId: '$filePath:$line',
      message: message,
      line: line,
      filePath: filePath,
      id: cleanId,
      authorName: authorName,
    );
  }

  /// Pins a review comment to a timeline bar/beat in `.tona/comments.json`
  /// without ever modifying `.tona` source files (`M8.7`).
  ReviewCommentThread pinTimelineBarBeatComment({
    required double barBeat,
    required String message,
    String? trackId,
    String? id,
    String? authorName,
  }) {
    final barNum =
        resolveMeterBarSpanAtBeat(
          beat: barBeat,
          baseTimeSignature: transport.timeSignature,
          meterChanges: songMeterChanges,
        ).barNumber;
    final cleanId = id ?? 'comment_bar_${barNum}_${++_commentsStore.seq}';
    return pinElementComment(
      elementKind: 'timeline_bar',
      elementId: 'bar_$barNum',
      message: message,
      trackId: trackId ?? 'main',
      barBeat: barBeat,
      id: cleanId,
      authorName: authorName,
    );
  }

  ReviewCommentThread? replyToReviewComment(
    String threadId,
    String replyMarkdown, {
    String? replyId,
    String? authorName,
  }) {
    final idx = _commentsStore.threads.indexWhere((t) => t.id == threadId);
    if (idx < 0) return null;
    final current = _commentsStore.threads[idx];
    final nowMs =
        DateTime.now().millisecondsSinceEpoch + (++_commentsStore.seq);
    final msg = ReviewCommentMessage(
      id: replyId ?? '${threadId}_reply_${current.messages.length + 1}',
      authorPeerId: localPeerId,
      authorName: authorName ?? localDisplayName,
      contentMarkdown: replyMarkdown,
      timestampMs: nowMs,
    );
    final updated = current.copyWith(
      messages: <ReviewCommentMessage>[...current.messages, msg],
    );
    _commentsStore.threads[idx] = updated;
    _persistCommentsToDisk();
    if (isWsSessionConnected) {
      collab.sendWsMessage(<String, Object?>{
        'type': 'reply_comment_thread',
        'thread_id': threadId,
        'reply_id': msg.id,
        'author_peer_id': localPeerId,
        'author_name': msg.authorName,
        'content_markdown': replyMarkdown,
        'timestamp_ms': msg.timestampMs,
      });
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'reply_review_comment',
      'thread_id': threadId,
      'reply_id': msg.id,
    });
    notifyStudioChanged();
    return updated;
  }

  void resolveReviewComment(String threadId) {
    double? resolvedBeat;
    String? resolvedText;
    final idx = _commentsStore.threads.indexWhere((t) => t.id == threadId);
    if (idx >= 0) {
      final target = _commentsStore.threads[idx];
      resolvedBeat = target.barBeat;
      resolvedText =
          target.messages.isNotEmpty
              ? target.messages.first.contentMarkdown
              : null;
      _commentsStore.threads[idx] = target.copyWith(status: 'resolved');
    }
    for (int i = 0; i < _commentsStore.threads.length; i++) {
      final t = _commentsStore.threads[i];
      if (!t.isResolved &&
          resolvedBeat != null &&
          t.barBeat == resolvedBeat &&
          resolvedText != null &&
          t.messages.isNotEmpty &&
          t.messages.first.contentMarkdown == resolvedText) {
        _commentsStore.threads[i] = t.copyWith(status: 'resolved');
      }
    }
    if (_commentsStore.activeOpenThreadId == threadId) {
      _commentsStore.activeOpenThreadId = null;
    }
    _persistCommentsToDisk();
    collab.resolveCommentPin(threadId);
    for (final pin in collab.timelineCommentPins) {
      if (!pin.isResolved &&
          resolvedBeat != null &&
          pin.startBeat == resolvedBeat &&
          (resolvedText == null || pin.commentText == resolvedText)) {
        collab.resolveCommentPin(pin.pinId);
      }
    }
    if (isWsSessionConnected) {
      collab.sendWsMessage(<String, Object?>{
        'type': 'resolve_comment_thread',
        'thread_id': threadId,
      });
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'resolve_review_comment',
      'thread_id': threadId,
    });
    notifyStudioChanged();
  }

  void ingestRemoteCommentThreadJson(Map<String, Object?> threadJson) {
    var incoming = ReviewCommentThread.fromJson(threadJson);
    if (incoming.id.isEmpty) return;
    final existingIdx = _commentsStore.threads.indexWhere(
      (t) => t.id == incoming.id,
    );
    if (existingIdx >= 0) {
      final prev = _commentsStore.threads[existingIdx];
      incoming = ReviewCommentThread(
        id: incoming.id,
        sessionHash: incoming.sessionHash,
        authorPeerId: incoming.authorPeerId,
        authorName: incoming.authorName,
        authorColor: incoming.authorColor,
        createdAtMs: incoming.createdAtMs,
        status: incoming.status,
        filePath: incoming.filePath ?? prev.filePath,
        line: incoming.line ?? prev.line,
        trackId: incoming.trackId ?? prev.trackId,
        barBeat: incoming.barBeat ?? prev.barBeat,
        elementKind: incoming.elementKind ?? prev.elementKind,
        elementId: incoming.elementId ?? prev.elementId,
        deviceId: incoming.deviceId ?? prev.deviceId,
        messages:
            incoming.messages.isNotEmpty ? incoming.messages : prev.messages,
      );
      _commentsStore.threads[existingIdx] = incoming;
    } else {
      final resolvedLine =
          incoming.line ??
          resolveScriptLineForUiElement(
            elementKind: incoming.elementKind,
            trackId: incoming.trackId,
            deviceId: incoming.deviceId,
            barBeat: incoming.barBeat,
          );
      if (resolvedLine != null && incoming.line == null) {
        incoming = incoming.copyWith(line: resolvedLine);
      }
      _commentsStore.threads.add(incoming);
    }
    _persistCommentsToDisk();
    notifyStudioChanged();
  }

  List<ReviewCommentThread> commentsForLine(
    int line, {
    String filePath = 'main.tona',
  }) {
    final normTarget = filePath.trim().isEmpty ? 'main.tona' : filePath.trim();
    return _commentsStore.threads
        .where((t) {
          final normThread =
              (t.filePath == null || t.filePath!.trim().isEmpty)
                  ? 'main.tona'
                  : t.filePath!.trim();
          return t.line == line && normThread == normTarget;
        })
        .toList(growable: false);
  }

  List<ReviewCommentThread> commentsForElement({
    String? elementKind,
    String? elementId,
    int? line,
    String? trackId,
    String? deviceId,
    double? barBeat,
  }) {
    return _commentsStore.threads
        .where((t) {
          if (elementKind == 'arrangement_clip') {
            if (t.elementKind == 'timeline_bar') return false;
            if (trackId != null &&
                t.trackId != null &&
                t.trackId!.isNotEmpty &&
                t.trackId != 'main' &&
                t.trackId != trackId) {
              return false;
            }
          }
          if (line != null && t.line == line) return true;
          if (elementId != null && t.elementId == elementId) return true;
          if (deviceId != null &&
              t.deviceId == deviceId &&
              (trackId == null || t.trackId == trackId)) {
            return true;
          }
          if (elementKind == 'track_header' &&
              trackId != null &&
              t.trackId == trackId &&
              t.deviceId == null &&
              t.barBeat == null) {
            return true;
          }
          if (barBeat != null &&
              t.barBeat != null &&
              (t.barBeat! - barBeat).abs() < 1e-4 &&
              (trackId == null || t.trackId == trackId)) {
            return true;
          }
          return false;
        })
        .toList(growable: false);
  }

  void rebaseCommentLinesOnRemoteEdit({
    required String oldSource,
    required String newSource,
    required int startByte,
    required int endByte,
    required String replacementText,
  }) {
    if (_commentsStore.threads.isEmpty || oldSource == newSource) return;
    int editLine = 1;
    int lineDelta = 0;
    if (startByte > 0 || endByte > 0 || replacementText.isNotEmpty) {
      final oldBytes = utf8.encode(oldSource);
      final s = startByte.clamp(0, oldBytes.length);
      final e = endByte.clamp(s, oldBytes.length);
      for (int i = 0; i < s; i++) {
        if (oldBytes[i] == 0x0A) editLine++;
      }
      int removedNewlines = 0;
      for (int i = s; i < e; i++) {
        if (oldBytes[i] == 0x0A) removedNewlines++;
      }
      int insertedNewlines = 0;
      for (int i = 0; i < replacementText.length; i++) {
        if (replacementText.codeUnitAt(i) == 0x0A) insertedNewlines++;
      }
      lineDelta = insertedNewlines - removedNewlines;
    } else {
      final oldLines = oldSource.split('\n');
      final newLines = newSource.split('\n');
      lineDelta = newLines.length - oldLines.length;
      final minLen = math.min(oldLines.length, newLines.length);
      for (int i = 0; i < minLen; i++) {
        if (oldLines[i] != newLines[i]) {
          editLine = i + 1;
          break;
        }
      }
    }
    if (lineDelta == 0) return;
    bool changed = false;
    for (int i = 0; i < _commentsStore.threads.length; i++) {
      final t = _commentsStore.threads[i];
      if (t.line != null && t.line! >= editLine) {
        _commentsStore.threads[i] = t.copyWith(
          line: math.max(1, t.line! + lineDelta),
        );
        changed = true;
      }
    }
    if (changed) {
      _persistCommentsToDisk();
    }
  }

  /// Upserts a cue marker at [beat] with [name] via a single `.tona` event without creating review comments.
  void upsertMarker(
    double beat,
    String name, {
    MarkerId? markerId,
    String? colorHex,
    double? oldBeat,
    String? oldLabel,
  }) {
    final safeBeat = math.max(0.0, beat);
    final clean =
        name.trim().isEmpty
            ? 'Cue ${(safeBeat / 4.0).floor() + 1}'
            : name.trim();
    final hex = colorHex ?? '#F59E0B';
    final prevArr = store.arrangementSlice;
    final existing = prevArr?.markers ?? const <MarkerSummary>[];
    final nextMarkers = <MarkerSummary>[];
    MarkerId? matchedId = markerId;
    bool replaced = false;
    for (final m in existing) {
      final matchesOld =
          (markerId != null && m.id == markerId) ||
          (oldLabel != null &&
              m.label.toLowerCase() == oldLabel.trim().toLowerCase()) ||
          (oldBeat != null && (m.position.value - oldBeat).abs() < 0.05) ||
          (oldLabel == null &&
              oldBeat == null &&
              (m.label.toLowerCase() == clean.toLowerCase() ||
                  (m.position.value - safeBeat).abs() < 0.05));
      if (matchesOld && !replaced) {
        matchedId ??= m.id;
        nextMarkers.add(
          MarkerSummary(
            id: matchedId,
            position: Beat(safeBeat),
            label: clean,
            colorHex: m.colorHex ?? hex,
          ),
        );
        replaced = true;
      } else {
        nextMarkers.add(m);
      }
    }
    if (!replaced) {
      int nextIdVal = 1;
      for (final m in nextMarkers) {
        if (m.id.value >= nextIdVal) nextIdVal = m.id.value + 1;
      }
      nextMarkers.add(
        MarkerSummary(
          id: matchedId ?? MarkerId(nextIdVal),
          position: Beat(safeBeat),
          label: clean,
          colorHex: hex,
        ),
      );
    }
    store.arrangementSliceNotifier.value = ArrangementSlice(
      sliceVersion: SliceVersion((prevArr?.sliceVersion.value ?? 0) + 1),
      clips: prevArr?.clips ?? const <ClipSummary>[],
      markers: nextMarkers,
      sections: prevArr?.sections ?? const <SectionSummary>[],
    );
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'upsert_marker',
      if (oldBeat != null) 'old_position_beats': oldBeat,
      if (oldLabel != null) 'old_label': oldLabel,
      'position_beats': safeBeat,
      'label': clean,
      if (colorHex != null) 'color_hex': colorHex,
    });
    notifyStudioChanged();
  }

  /// Deletes a cue marker at [beat] with [name] via a single `.tona` event.
  void deleteMarker(double beat, String name, {String? markerId}) {
    final mid = MarkerId(
      int.tryParse(markerId ?? '') ?? (name.hashCode.abs() % 100000),
    );
    final prevArr = store.arrangementSlice;
    if (prevArr != null && prevArr.markers.isNotEmpty) {
      final remaining =
          prevArr.markers
              .where(
                (m) =>
                    !(markerId != null && '${m.id.value}' == markerId) &&
                    !(m.label.toLowerCase() == name.trim().toLowerCase() &&
                        (m.position.value - beat).abs() < 0.05),
              )
              .toList();
      store.arrangementSliceNotifier.value = ArrangementSlice(
        sliceVersion: SliceVersion(prevArr.sliceVersion.value + 1),
        clips: prevArr.clips,
        markers: remaining,
        sections: prevArr.sections,
      );
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'delete_marker',
      'marker_id': mid.value,
      'position_beats': beat,
      'label': name,
    });
    notifyStudioChanged();
  }
}
