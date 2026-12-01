import 'package:flutter/foundation.dart';

import '../../core/models/studio_models.dart';
import '../../core/protocol/studio_protocol.g.dart';

/// Represents a follow action for a scene row inside `live { }` (`SPEC.md` §16.1).
@immutable
class LiveFollowAction {
  const LiveFollowAction({
    required this.section,
    this.repeats = 1,
    required this.target,
  });

  /// Section name without `#` prefix (e.g. `intro`, `build`, `drop`).
  final String section;

  /// Repetitions before follow action triggers (default 1).
  final int repeats;

  /// Target destination: `#section`, `next`, `stop`, or `back`.
  final String target;

  /// Human-readable badge text (e.g. `x2 then #break`, `then random`, `then first`, `then stop`).
  String get badgeText {
    final lower = target.toLowerCase();
    final isKeywordTarget =
        lower == 'next' ||
        lower == 'repeat' ||
        lower == 'random' ||
        lower == 'first' ||
        lower == 'stop' ||
        lower == 'back';
    final cleanTarget =
        target.startsWith('#') || isKeywordTarget ? lower : '#$target';
    if (repeats > 1) {
      return 'x$repeats then $cleanTarget';
    }
    return 'then $cleanTarget';
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is LiveFollowAction &&
          other.section == section &&
          other.repeats == repeats &&
          other.target == target;

  @override
  int get hashCode => Object.hash(section, repeats, target);

  @override
  String toString() => '$section: $badgeText';
}

/// Represents the evaluated or protocol-derived state of a `live { }` block (`SPEC.md` §16.1).
@immutable
class ParsedLiveBlock {
  const ParsedLiveBlock({
    this.launchQuantization = '1bar',
    this.quantizedBeats = 4.0,
    this.followActions = const <String, LiveFollowAction>{},
    this.isLegacyPerform = false,
  });

  /// Raw launch quantization string (e.g. `1bar`, `4bars`, `1beat`, `0beats`).
  final String launchQuantization;

  /// Evaluated quantization in beats (4.0 for `1bar` at 4/4 meter).
  final double quantizedBeats;

  /// Follow action rows keyed by lowercase section name.
  final Map<String, LiveFollowAction> followActions;

  /// Whether the block used deprecated `perform { }` keyword.
  final bool isLegacyPerform;

  /// Resolves the follow action for a given section name.
  LiveFollowAction? getActionForSection(String sectionName) {
    final clean =
        sectionName.trim().startsWith('#')
            ? sectionName.trim().substring(1).toLowerCase()
            : sectionName.trim().toLowerCase();
    return followActions[clean];
  }

  /// Resolves the badge string for a section (e.g. `x2 then #break`), or fallback.
  String getBadgeForSection(String sectionName, {String fallback = 'loop'}) {
    final action = getActionForSection(sectionName);
    if (action != null) {
      return action.badgeText;
    }
    return fallback;
  }
}

/// Protocol state projector for `live { }` performance blocks (`SPEC.md` §16.1).
///
/// Prioritizes [LiveSlice] and [TonaDocumentLens] SSOT state from Rust.
class LiveSyntaxParser {
  const LiveSyntaxParser._();

  /// Resolves follow actions from protocol [LiveSlice], [TonaDocumentLens], and optional [codeText].
  static ParsedLiveBlock fromProtocol({
    LiveSlice? liveSlice,
    TonaDocumentLens? lens,
    Map<int, String>? sceneFollowActions,
    List<String>? sectionNames,
    double beatsPerBar = 4.0,
    String? codeText,
  }) {
    final base =
        (codeText != null && codeText.isNotEmpty)
            ? _parseCodeText(codeText, beatsPerBar: beatsPerBar)
            : ParsedLiveBlock(quantizedBeats: beatsPerBar);
    final followActions = <String, LiveFollowAction>{...base.followActions};
    final lensNames = lens?.sections
        .map((SectionLens s) => s.name)
        .toList(growable: false);
    final names =
        (sectionNames != null && sectionNames.isNotEmpty)
            ? sectionNames
            : ((lensNames != null && lensNames.isNotEmpty)
                ? lensNames
                : (codeText != null && codeText.isNotEmpty
                    ? _extractSectionHeaderNames(codeText)
                    : const <String>[]));

    if (liveSlice != null) {
      for (final scene in liveSlice.scenes) {
        final rawSecName =
            scene.index < names.length
                ? names[scene.index]
                : 'scene_${scene.index}';
        final secName = rawSecName.replaceFirst('#', '').trim();
        final action = scene.action;
        if (action != null && action.isNotEmpty) {
          followActions[secName.toLowerCase()] = _parseActionBadge(
            secName,
            action,
          );
        }
      }
    }

    if (sceneFollowActions != null) {
      for (final entry in sceneFollowActions.entries) {
        final idx = entry.key;
        final rawSecName = idx < names.length ? names[idx] : 'scene_$idx';
        final secName = rawSecName.replaceFirst('#', '').trim();
        final action = entry.value;
        if (action.isNotEmpty) {
          followActions[secName.toLowerCase()] = _parseActionBadge(
            secName,
            action,
          );
        }
      }
    }

    return ParsedLiveBlock(
      launchQuantization: base.launchQuantization,
      quantizedBeats: base.quantizedBeats,
      followActions: Map<String, LiveFollowAction>.unmodifiable(followActions),
      isLegacyPerform: base.isLegacyPerform,
    );
  }

  static LiveFollowAction _parseActionBadge(
    String sectionName,
    String actionBadge,
  ) {
    final tokens =
        actionBadge.trim().split(' ').where((s) => s.isNotEmpty).toList();
    var repeats = 1;
    var target = 'next';
    if (tokens.isNotEmpty && tokens[0].toLowerCase().startsWith('x')) {
      repeats = int.tryParse(tokens[0].substring(1)) ?? 1;
      if (tokens.length >= 3 && tokens[1].toLowerCase() == 'then') {
        target = tokens[2];
      } else if (tokens.length >= 2) {
        target = tokens[1];
      }
    } else if (tokens.isNotEmpty &&
        tokens[0].toLowerCase() == 'then' &&
        tokens.length >= 2) {
      target = tokens[1];
    } else if (tokens.isNotEmpty) {
      target = tokens.last;
    }
    final lowerTarget = target.toLowerCase();
    if (lowerTarget == 'next' ||
        lowerTarget == 'repeat' ||
        lowerTarget == 'random' ||
        lowerTarget == 'first' ||
        lowerTarget == 'stop' ||
        lowerTarget == 'back') {
      target = lowerTarget;
    } else if (!target.startsWith('#')) {
      target = '#$target';
    }
    return LiveFollowAction(
      section: sectionName,
      repeats: repeats,
      target: target,
    );
  }

  /// Projects `live { }` state by parsing [codeText] and overlaying [liveSlice] / [sceneFollowActions] protocol overrides.
  static ParsedLiveBlock parse(
    String codeText, {
    double beatsPerBar = 4.0,
    LiveSlice? liveSlice,
    TonaDocumentLens? lens,
    Map<int, String>? sceneFollowActions,
    List<String>? sectionNames,
  }) {
    if ((liveSlice != null && liveSlice.scenes.isNotEmpty) ||
        (sceneFollowActions != null && sceneFollowActions.isNotEmpty)) {
      return fromProtocol(
        liveSlice: liveSlice,
        lens: lens,
        sceneFollowActions: sceneFollowActions,
        sectionNames: sectionNames,
        beatsPerBar: beatsPerBar,
        codeText: codeText,
      );
    }
    return _parseCodeText(codeText, beatsPerBar: beatsPerBar);
  }

  static ParsedLiveBlock _parseCodeText(
    String codeText, {
    double beatsPerBar = 4.0,
  }) {
    if (codeText.isEmpty) {
      return ParsedLiveBlock(quantizedBeats: beatsPerBar);
    }
    final extracted = _extractLiveBlockBody(codeText);
    if (extracted == null) {
      return ParsedLiveBlock(quantizedBeats: beatsPerBar);
    }
    final (String body, bool isLegacy) = extracted;

    var launchQuant = '1bar';
    var quantBeats = beatsPerBar;
    final followActions = <String, LiveFollowAction>{};

    for (final raw in body.split('\n')) {
      final commentIdx = raw.indexOf('//');
      final line =
          (commentIdx >= 0 ? raw.substring(0, commentIdx) : raw).trim();
      if (line.isEmpty) continue;
      if (line.startsWith('launch:')) {
        launchQuant = line.substring(7).trim();
        quantBeats = _quantToBeats(launchQuant, beatsPerBar);
      } else if (line.startsWith('#')) {
        final parts = line.split(' ').where((s) => s.isNotEmpty).toList();
        final sec = parts.first.substring(1);
        followActions[sec.toLowerCase()] = _parseActionBadge(
          sec,
          parts.skip(1).join(' '),
        );
      }
    }

    return ParsedLiveBlock(
      launchQuantization: launchQuant,
      quantizedBeats: quantBeats,
      followActions: Map<String, LiveFollowAction>.unmodifiable(followActions),
      isLegacyPerform: isLegacy,
    );
  }

  static (String body, bool isLegacy)? _extractLiveBlockBody(String codeText) {
    final liveBody = _extractKeywordBlock(codeText, 'live');
    if (liveBody != null) {
      return (liveBody, false);
    }
    final performBody = _extractKeywordBlock(codeText, 'perform');
    if (performBody != null) {
      return (performBody, true);
    }
    return null;
  }

  static bool _isIdentChar(int cu) {
    return (cu >= 0x30 && cu <= 0x39) ||
        (cu >= 0x41 && cu <= 0x5A) ||
        (cu >= 0x61 && cu <= 0x7A) ||
        cu == 0x5F ||
        cu == 0x23;
  }

  static bool _isWhitespace(int cu) {
    return cu == 0x20 || cu == 0x09 || cu == 0x0A || cu == 0x0D;
  }

  static String? _extractKeywordBlock(String codeText, String keyword) {
    int i = 0;
    final len = codeText.length;
    while (i < len) {
      final cu = codeText.codeUnitAt(i);
      if (cu == 0x2F && i + 1 < len && codeText.codeUnitAt(i + 1) == 0x2F) {
        i += 2;
        while (i < len && codeText.codeUnitAt(i) != 0x0A) {
          i++;
        }
        continue;
      }
      if (cu == 0x22) {
        i++;
        while (i < len) {
          final sc = codeText.codeUnitAt(i);
          if (sc == 0x5C && i + 1 < len) {
            i += 2;
            continue;
          }
          i++;
          if (sc == 0x22) break;
        }
        continue;
      }
      if (codeText.startsWith(keyword, i)) {
        final leftOk = i == 0 || !_isIdentChar(codeText.codeUnitAt(i - 1));
        final afterKw = i + keyword.length;
        final rightOk =
            afterKw == len || !_isIdentChar(codeText.codeUnitAt(afterKw));
        if (leftOk && rightOk) {
          int cursor = afterKw;
          while (cursor < len) {
            final c = codeText.codeUnitAt(cursor);
            if (_isWhitespace(c)) {
              cursor++;
            } else if (c == 0x2F &&
                cursor + 1 < len &&
                codeText.codeUnitAt(cursor + 1) == 0x2F) {
              cursor += 2;
              while (cursor < len && codeText.codeUnitAt(cursor) != 0x0A) {
                cursor++;
              }
            } else {
              break;
            }
          }
          if (cursor < len && codeText.codeUnitAt(cursor) == 0x7B) {
            final openIdx = cursor;
            int depth = 1;
            int scan = openIdx + 1;
            while (scan < len && depth > 0) {
              final sc = codeText.codeUnitAt(scan);
              if (sc == 0x2F &&
                  scan + 1 < len &&
                  codeText.codeUnitAt(scan + 1) == 0x2F) {
                scan += 2;
                while (scan < len && codeText.codeUnitAt(scan) != 0x0A) {
                  scan++;
                }
                continue;
              }
              if (sc == 0x7B) {
                depth++;
              } else if (sc == 0x7D) {
                depth--;
                if (depth == 0) {
                  return codeText.substring(openIdx + 1, scan);
                }
              }
              scan++;
            }
          }
        }
      }
      i++;
    }
    return null;
  }

  static List<String> _extractSectionHeaderNames(String codeText) {
    final result = <String>[];
    for (final raw in codeText.split('\n')) {
      final commentIdx = raw.indexOf('//');
      final line =
          (commentIdx >= 0 ? raw.substring(0, commentIdx) : raw).trim();
      if (line.startsWith('#') && line.endsWith('{')) {
        final firstToken = line.split(' ').first.substring(1).trim();
        if (firstToken.isNotEmpty && !result.contains(firstToken)) {
          result.add(firstToken);
        }
      }
    }
    return result;
  }

  static double _quantToBeats(String quantStr, double beatsPerBar) {
    final lower = quantStr.trim().toLowerCase();
    if (lower == '0' ||
        lower == '0beats' ||
        lower == '0.beats' ||
        lower == '0beat' ||
        lower == '0.beat' ||
        lower.startsWith('0.b') ||
        lower == 'none' ||
        lower == 'immediate') {
      return 0.0;
    }
    if (lower.startsWith('0') && !lower.startsWith('0.')) return 0.0;
    if (lower == '1/16') return 0.25;
    if (lower == '1/8') return 0.5;
    if (lower == '1/4' || lower == '1beat' || lower == '1.beat') return 1.0;
    int numEnd = 0;
    bool seenDot = false;
    while (numEnd < lower.length) {
      final cu = lower.codeUnitAt(numEnd);
      if (cu >= 0x30 && cu <= 0x39) {
        numEnd++;
      } else if (cu == 0x2E &&
          !seenDot &&
          numEnd + 1 < lower.length &&
          lower.codeUnitAt(numEnd + 1) >= 0x30 &&
          lower.codeUnitAt(numEnd + 1) <= 0x39) {
        seenDot = true;
        numEnd++;
      } else {
        break;
      }
    }
    final numVal =
        numEnd > 0 ? (double.tryParse(lower.substring(0, numEnd)) ?? 1.0) : 1.0;
    if (numVal == 0.0) return 0.0;
    return lower.contains('beat') ? numVal : numVal * beatsPerBar;
  }
}
