import 'dart:convert' show utf8;
import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/models/studio_models.dart';

/// Canonical `SPEC.md` §Lanes automation curve shapes (`#smooth`, `#lin`, `#exp`, `#step`).
enum AutomationSpecCurveTag {
  smooth('#smooth', 'Smooth', 'Smooth Cubic Curve', TonaIcon.curveSmooth),
  lin('#lin', 'Linear', 'Linear Ramp Curve', TonaIcon.curveLinear),
  exp('#exp', 'Exp', 'Exponential Curve', TonaIcon.curveExp),
  step('#step', 'Step', 'Step Hold Curve', TonaIcon.curveStep);

  const AutomationSpecCurveTag(this.tag, this.label, this.tooltip, this.icon);

  final String tag;
  final String label;
  final String tooltip;
  final TonaIcon icon;

  /// Tension threshold separating `#smooth` from `#exp` (positive) and `#lin` (negative)
  /// during vertical midpoint handle drags.
  static const double midpointShapeThreshold = 0.18;

  /// Normalizes any raw curve identifier or tag into a valid `SPEC.md` curve enum.
  static AutomationSpecCurveTag fromRaw(String? raw) {
    if (raw == null) return AutomationSpecCurveTag.smooth;
    final trimmed = raw.trim().toLowerCase();
    if (trimmed.isEmpty) return AutomationSpecCurveTag.smooth;
    final stripped = trimmed.startsWith('#') ? trimmed.substring(1) : trimmed;
    return switch (stripped) {
      'lin' || 'linear' => AutomationSpecCurveTag.lin,
      'exp' ||
      'exponential' ||
      'log' ||
      'logarithmic' => AutomationSpecCurveTag.exp,
      'step' || 'hold' || 'instant' => AutomationSpecCurveTag.step,
      _ => AutomationSpecCurveTag.smooth,
    };
  }

  /// Maps vertical midpoint handle tension in `[-1.0, 1.0]` to a valid `SPEC.md` curve shape.
  static AutomationSpecCurveTag fromMidpointTension(double tension) {
    if (tension >= midpointShapeThreshold) {
      return AutomationSpecCurveTag.exp;
    }
    if (tension <= -midpointShapeThreshold) {
      return AutomationSpecCurveTag.lin;
    }
    return AutomationSpecCurveTag.smooth;
  }

  /// Seed tension corresponding to this curve shape when beginning a midpoint handle drag.
  double get seedMidpointTension => switch (this) {
    AutomationSpecCurveTag.exp => 0.40,
    AutomationSpecCurveTag.lin => -0.40,
    AutomationSpecCurveTag.smooth || AutomationSpecCurveTag.step => 0.0,
  };
}

/// Physical unit for automation lane parameters with formatting support.
enum AutomationUnit {
  hz('Hz'),
  db('dB'),
  percent('%'),
  bpm('BPM'),
  linear('');

  const AutomationUnit(this.symbol);
  final String symbol;

  /// Formats a raw numeric value into its natural human-readable unit representation.
  String formatValue(double val) {
    switch (this) {
      case AutomationUnit.hz:
        if (val >= 1000.0) {
          return '${(val / 1000.0).toStringAsFixed(1)} kHz';
        }
        return '${val.toStringAsFixed(0)} Hz';
      case AutomationUnit.db:
        final prefix = val > 0 ? '+' : '';
        return '$prefix${val.toStringAsFixed(1)} dB';
      case AutomationUnit.percent:
        return '${val.toStringAsFixed(1)}%';
      case AutomationUnit.bpm:
        return '${val.toStringAsFixed(1)} BPM';
      case AutomationUnit.linear:
        return val.toStringAsFixed(2);
    }
  }
}

/// Immutable data point on an automation lane.
@immutable
class AutomationPointData {
  const AutomationPointData({
    required this.beat,
    required this.value,
    this.curveType = '#smooth',
    this.tension = 0.0,
  });

  final double beat;
  final double value;
  final String curveType;
  final double tension;

  AutomationPointData copyWith({
    double? beat,
    double? value,
    String? curveType,
    double? tension,
  }) => AutomationPointData(
    beat: beat ?? this.beat,
    value: value ?? this.value,
    curveType: curveType ?? this.curveType,
    tension: tension ?? this.tension,
  );
}

/// State container for a single collapsible automation lane.
class AutomationLaneData {
  AutomationLaneData({
    required this.laneId,
    required this.parameterPath,
    required this.unit,
    this.minValue = 0.0,
    this.maxValue = 1.0,
    this.defaultValue = 0.5,
    List<AutomationPointData>? points,
    this.isExpanded = true,
  }) : points =
           points != null
               ? List<AutomationPointData>.from(points)
               : <AutomationPointData>[];

  final int laneId;
  final String parameterPath;
  final AutomationUnit unit;
  final double minValue;
  final double maxValue;
  final double defaultValue;
  final List<AutomationPointData> points;
  bool isExpanded;
}

/// Descriptor for a selectable parameter lane in the Bottom Detail Tray.
typedef AutomationLaneSpec =
    ({
      String label,
      String targetPath,
      String paramName,
      AutomationUnit unit,
      double minVal,
      double maxVal,
    });

/// Converts normalized `[0.0, 1.0]` automation value into physical domain value.
double normToAutomationDomain(
  double norm,
  AutomationUnit unit,
  double minVal,
  double maxVal,
) =>
    (unit == AutomationUnit.hz && minVal > 0.0 && maxVal > minVal)
        ? (minVal * math.pow(maxVal / minVal, norm.clamp(0.0, 1.0)))
            .toDouble()
            .clamp(minVal, maxVal)
        : (minVal + norm.clamp(0.0, 1.0) * (maxVal - minVal));

/// Converts physical domain automation value into normalized `[0.0, 1.0]` height.
double automationDomainToNorm(
  double val,
  AutomationUnit unit,
  double minVal,
  double maxVal,
) =>
    (unit == AutomationUnit.hz && minVal > 0.0 && maxVal > minVal)
        ? (math.log(val.clamp(minVal, maxVal) / minVal) /
                math.log(maxVal / minVal))
            .clamp(0.0, 1.0)
        : ((maxVal - minVal).abs() > 1e-6
            ? ((val - minVal) / (maxVal - minVal)).clamp(0.0, 1.0)
            : 0.5);

/// Builds an [AutomationLaneSpec] from a canonical Tonalang target path.
AutomationLaneSpec buildAutomationLaneSpecForTarget(
  String targetPath, {
  String? displayLabel,
  String? unitHint,
}) {
  final clean = targetPath.trim();
  final low = clean.toLowerCase();
  if (low == 'bpm' || low == 'master.bpm' || low == 'tempo') {
    return (
      label: 'Master Tempo (BPM)',
      targetPath: 'bpm',
      paramName: 'bpm',
      unit: AutomationUnit.bpm,
      minVal: 60.0,
      maxVal: 220.0,
    );
  }
  final dot = clean.indexOf('.');
  final paramName = dot > 0 ? clean.substring(dot + 1) : clean;
  final pLow = paramName.toLowerCase();
  final uLow = (unitHint ?? '').toLowerCase().replaceFirst('.', '');
  final unit =
      (uLow == 'hz' ||
              uLow == 'khz' ||
              pLow.endsWith('cutoff') ||
              pLow.endsWith('freq'))
          ? AutomationUnit.hz
          : ((uLow == 'db' ||
                  pLow.endsWith('gain') ||
                  pLow.endsWith('volume') ||
                  pLow.contains('send_'))
              ? AutomationUnit.db
              : AutomationUnit.percent);
  final (minV, maxV) = switch (unit) {
    AutomationUnit.hz => (20.0, 20000.0),
    AutomationUnit.db => (-24.0, 6.0),
    AutomationUnit.bpm => (60.0, 220.0),
    _ => (0.0, 100.0),
  };
  return (
    label:
        displayLabel ??
        (unit == AutomationUnit.hz
            ? '$paramName (Hz)'
            : (unit == AutomationUnit.db ? '$paramName (dB)' : paramName)),
    targetPath: clean,
    paramName: paramName,
    unit: unit,
    minVal: minV,
    maxVal: maxV,
  );
}

/// Resolves all selectable [AutomationLaneSpec] items for [targetTrackId].
List<AutomationLaneSpec> resolveTrackAutomationLaneSpecs({
  required TonaStudioController controller,
  required String targetTrackId,
  required List<String> extraTargets,
  required List<String> defaultLaneLabels,
}) {
  final specs = <AutomationLaneSpec>[];
  final seenTargets = <String>{};
  void addSpec(AutomationLaneSpec s) {
    if (seenTargets.add(s.targetPath.toLowerCase())) specs.add(s);
  }

  // Place Cutoff at lane index 0 on melodic tracks while preserving drum-track parameter order.
  final instMod =
      controller.lens.instruments
          .where((i) => i.instrumentId == targetTrackId)
          .firstOrNull
          ?.moduleType
          .toLowerCase() ??
      '';
  final chain =
      controller.lens.deviceChains
          .where((c) => c.trackName == targetTrackId)
          .firstOrNull;
  final chainMod = chain?.devices.firstOrNull?.methodName.toLowerCase() ?? '';
  final isDrumTrack =
      instMod.contains('drum') ||
      chainMod.contains('drum') ||
      (instMod.isEmpty &&
          chainMod.isEmpty &&
          controller.lens.drumPatterns.any(
            (DrumPatternLens d) => d.instrumentId == targetTrackId,
          ));
  final hasCutoffInCode = controller.lens.inCodeValues.any(
    (InCodeValueLens v) =>
        v.ownerId == targetTrackId &&
        v.numericValue != null &&
        v.paramName.toLowerCase().contains('cutoff'),
  );
  if (!isDrumTrack || hasCutoffInCode) {
    addSpec(
      buildAutomationLaneSpecForTarget(
        '$targetTrackId.cutoff',
        displayLabel: 'Cutoff (Hz)',
        unitHint: 'hz',
      ),
    );
  }
  for (final v in controller.lens.inCodeValues) {
    if (v.numericValue != null &&
        v.ownerId == targetTrackId &&
        v.ownerId != 'global') {
      final rawUnit = (v.unit ?? '').toLowerCase().replaceFirst('.', '');
      final unit =
          (rawUnit == 'khz' || v.paramName.toLowerCase() == 'cutoff')
              ? 'hz'
              : rawUnit;
      addSpec(
        buildAutomationLaneSpecForTarget(
          '$targetTrackId.${v.paramName}',
          displayLabel:
              unit.isNotEmpty ? '${v.paramName} ($unit)' : v.paramName,
          unitHint: unit,
        ),
      );
    }
  }
  if (chain != null) {
    for (final dev in chain.devices) {
      final stage = dev.methodName.trim().toLowerCase();
      if (stage.isEmpty) continue;
      final params = switch (stage) {
        'delay' || 'pingpongdelay' => const <String>['mix', 'feedback'],
        'reverb' || 'hall' => const <String>['mix', 'decay'],
        'lpf' || 'hpf' || 'bpf' || 'filter' => const <String>['cutoff', 'res'],
        'eq' => const <String>['low_gain', 'high_gain'],
        'chorus' || 'flanger' || 'phaser' => const <String>['mix', 'rate'],
        'compress' || 'compressor' => const <String>['threshold', 'ratio'],
        _ => const <String>['mix'],
      };
      for (final p in params) {
        addSpec(
          buildAutomationLaneSpecForTarget(
            '$targetTrackId.$stage.$p',
            displayLabel: '$stage.$p',
          ),
        );
      }
    }
  }
  for (final extra in extraTargets) {
    if (extra == 'bpm' || extra.startsWith('$targetTrackId.')) {
      addSpec(buildAutomationLaneSpecForTarget(extra));
    }
  }
  for (final lbl in defaultLaneLabels) {
    final (String? p, String u) = switch (lbl) {
      'Cutoff (Hz)' => ('cutoff', 'hz'),
      'Resonance' => ('res', ''),
      'Volume (dB)' => ('gain', 'db'),
      'Pan' => ('pan', ''),
      'Drive' => ('drive', ''),
      'Reverb Mix' => ('mix', ''),
      _ => (null, ''),
    };
    addSpec(
      p == null
          ? buildAutomationLaneSpecForTarget('bpm', displayLabel: lbl)
          : buildAutomationLaneSpecForTarget(
            '$targetTrackId.$p',
            displayLabel: lbl,
            unitHint: u,
          ),
    );
  }
  return specs;
}

/// Resolves normalized `[0.0, 1.0]` baseline parameter height from [controller]'s AST lens.
double resolveBaseAutomationNormForTrack(
  TonaStudioController controller,
  String trackId,
  String paramName,
) {
  if (paramName == 'bpm') {
    return ((controller.transport.bpm - 60.0) / 160.0).clamp(0.05, 0.95);
  }
  final lensVal =
      paramName == 'cutoff'
          ? (controller.cutoffLensForTrack(trackId) ??
              (controller.selectedInstrumentId == null
                  ? controller.activeCutoffLens
                  : null))
          : controller.lens.inCodeValues
              .where(
                (InCodeValueLens v) =>
                    (v.ownerId == trackId || v.ownerId.isEmpty) &&
                    v.paramName.toLowerCase().contains(paramName),
              )
              .lastOrNull;
  if (lensVal?.numericValue != null) {
    if (paramName == 'cutoff') {
      return automationDomainToNorm(
        lensVal!.frequencyHzValue ?? lensVal.numericValue!,
        AutomationUnit.hz,
        20.0,
        20000.0,
      ).clamp(0.02, 0.98);
    }
    final span = lensVal!.maxVal - lensVal.minVal;
    return span.abs() > 1e-6
        ? ((lensVal.numericValue! - lensVal.minVal) / span).clamp(0.05, 0.95)
        : 0.50;
  }
  return paramName == 'cutoff'
      ? automationDomainToNorm(
        controller.activeTrackFilterCutoffHz,
        AutomationUnit.hz,
        20.0,
        20000.0,
      ).clamp(0.02, 0.98)
      : 0.50;
}

(int, int)? _findSongBodyCharSpan(String source) {
  final n = source.length;
  var i = 0;
  while (i < n) {
    final c = source.codeUnitAt(i);
    if (c == 0x2F && i + 1 < n && source.codeUnitAt(i + 1) == 0x2F) {
      while (i < n && source.codeUnitAt(i) != 0x0A) {
        i++;
      }
      continue;
    }
    if (c == 0x22) {
      i++;
      while (i < n) {
        if (source.codeUnitAt(i) == 0x5C) {
          i += 2;
          continue;
        }
        if (source.codeUnitAt(i) == 0x22) {
          i++;
          break;
        }
        i++;
      }
      continue;
    }
    final isWordStart = i == 0 || !_isIdentCodeUnit(source.codeUnitAt(i - 1));
    if (isWordStart &&
        i + 4 <= n &&
        source.substring(i, i + 4) == 'song' &&
        (i + 4 == n || !_isIdentCodeUnit(source.codeUnitAt(i + 4)))) {
      var j = i + 4;
      while (j < n && _isWhitespaceCodeUnit(source.codeUnitAt(j))) {
        j++;
      }
      if (j < n && source.codeUnitAt(j) == 0x7B) {
        final bodyStart = j + 1;
        var depth = 1;
        var k = bodyStart;
        while (k < n && depth > 0) {
          final kc = source.codeUnitAt(k);
          if (kc == 0x2F && k + 1 < n && source.codeUnitAt(k + 1) == 0x2F) {
            while (k < n && source.codeUnitAt(k) != 0x0A) {
              k++;
            }
            continue;
          }
          if (kc == 0x22) {
            k++;
            while (k < n) {
              if (source.codeUnitAt(k) == 0x5C) {
                k += 2;
                continue;
              }
              if (source.codeUnitAt(k) == 0x22) {
                k++;
                break;
              }
              k++;
            }
            continue;
          }
          if (kc == 0x7B) depth++;
          if (kc == 0x7D) depth--;
          if (depth == 0) return (bodyStart, k);
          k++;
        }
      }
    }
    i++;
  }
  return null;
}

bool _isWhitespaceCodeUnit(int c) =>
    c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D;

bool _isIdentCodeUnit(int c) =>
    (c >= 0x30 && c <= 0x39) ||
    (c >= 0x41 && c <= 0x5A) ||
    (c >= 0x61 && c <= 0x7A) ||
    c == 0x5F ||
    c == 0x2E;

String _stripLineComment(String line) {
  var inQuotes = false;
  for (int i = 0; i < line.length; i++) {
    final c = line.codeUnitAt(i);
    if (c == 0x5C && inQuotes) {
      i++;
      continue;
    }
    if (c == 0x22) inQuotes = !inQuotes;
    if (!inQuotes &&
        c == 0x2F &&
        i + 1 < line.length &&
        line.codeUnitAt(i + 1) == 0x2F) {
      return line.substring(0, i);
    }
  }
  return line;
}

List<String> _splitWhitespaceTokens(String text) {
  final tokens = <String>[];
  var i = 0;
  final n = text.length;
  while (i < n) {
    while (i < n && _isWhitespaceCodeUnit(text.codeUnitAt(i))) {
      i++;
    }
    if (i >= n) break;
    final start = i;
    while (i < n && !_isWhitespaceCodeUnit(text.codeUnitAt(i))) {
      i++;
    }
    tokens.add(text.substring(start, i));
  }
  return tokens;
}

double? _parseSongPosTokenToBeat(String rawPos, double beatsPerBar) {
  final clean =
      rawPos.endsWith(':')
          ? rawPos.substring(0, rawPos.length - 1).trim()
          : rawPos.trim();
  if (clean.isEmpty) return null;
  final bpb = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
  double relOffset = 0.0;
  var basePart = clean;
  final plusIdx = clean.indexOf('+');
  if (plusIdx > 0) {
    basePart = clean.substring(0, plusIdx);
    final offPart = _parseNumericPrefix(clean.substring(plusIdx + 1));
    if (offPart != null) {
      final (double offVal, String offUnit) = offPart;
      relOffset = offUnit.startsWith('bar') ? offVal * bpb : offVal;
    }
  }
  final dotIdx = basePart.indexOf('.');
  if (dotIdx > 0) {
    final bar = int.tryParse(basePart.substring(0, dotIdx));
    final beat = int.tryParse(basePart.substring(dotIdx + 1));
    if (bar == null || beat == null) return null;
    return math.max(0.0, (bar - 1) * bpb + (beat - 1) + relOffset);
  }
  final bar = int.tryParse(basePart);
  if (bar == null) return null;
  return math.max(0.0, (bar - 1) * bpb + relOffset);
}

(double, String)? _parseNumericPrefix(String raw) {
  final s = raw.trim().toLowerCase();
  if (s.isEmpty) return null;
  var end = 0;
  if (s.startsWith('-') || s.startsWith('+')) end = 1;
  var seenDot = false;
  while (end < s.length) {
    final c = s.codeUnitAt(end);
    if (c >= 0x30 && c <= 0x39) {
      end++;
    } else if (c == 0x2E && !seenDot) {
      seenDot = true;
      end++;
    } else {
      break;
    }
  }
  final val = double.tryParse(s.substring(0, end));
  if (val == null) return null;
  final unit = s.substring(end).trim().replaceFirst('.', '');
  return (val, unit);
}

double? _parseAutomationValueToken(String rawVal) {
  final parsed = _parseNumericPrefix(rawVal);
  if (parsed == null) return null;
  final (double numVal, String unit) = parsed;
  if (unit == 'khz') return numVal * 1000.0;
  return numVal;
}

/// Returns `true` if `song { ... }` in [source] contains an explicit lane row for [canonicalTarget].
bool hasSongAutomationLaneInSource(String source, String canonicalTarget) {
  final targetLower = canonicalTarget.trim().toLowerCase();
  if (targetLower.isEmpty) return false;
  final bodySpan = _findSongBodyCharSpan(source);
  if (bodySpan == null) return false;
  final body = source.substring(bodySpan.$1, bodySpan.$2);
  for (final rawLine in body.split('\n')) {
    final clean = _stripLineComment(rawLine).trim();
    if (clean.isEmpty || !clean.contains(':')) continue;
    final tokens = _splitWhitespaceTokens(clean);
    if (tokens.isNotEmpty && tokens.first.toLowerCase() == targetLower) {
      return true;
    }
  }
  return false;
}

/// Returns the UTF-8 `(startByte, endByte)` span of the `<canonicalTarget>` lane row inside
/// `song { ... }`, or `null` when absent.
(int, int)? findSongAutomationLaneByteSpan(
  String source,
  String canonicalTarget,
) {
  final targetLower = canonicalTarget.trim().toLowerCase();
  if (targetLower.isEmpty) return null;
  final bodySpan = _findSongBodyCharSpan(source);
  if (bodySpan == null) return null;
  var cursor = bodySpan.$1;
  final bodyEnd = bodySpan.$2;
  while (cursor < bodyEnd) {
    var lineEnd = source.indexOf('\n', cursor);
    final hasNewline = lineEnd != -1 && lineEnd < bodyEnd;
    if (!hasNewline) lineEnd = bodyEnd;
    final rawLine = source.substring(cursor, lineEnd);
    final clean = _stripLineComment(rawLine).trim();
    if (clean.isNotEmpty && clean.contains(':')) {
      final tokens = _splitWhitespaceTokens(clean);
      if (tokens.isNotEmpty && tokens.first.toLowerCase() == targetLower) {
        final removeEndChar = hasNewline ? lineEnd + 1 : lineEnd;
        final startByte = utf8.encode(source.substring(0, cursor)).length;
        final endByte = utf8.encode(source.substring(0, removeEndChar)).length;
        return (startByte, endByte);
      }
    }
    cursor = hasNewline ? lineEnd + 1 : bodyEnd;
  }
  return null;
}

/// Parses breakpoints (domain values + canonical `SPEC.md` curve tags) from `song { <target> ... }`
/// in [source] without `RegExp`.
List<AutomationPointData> parseSongAutomationLaneFromSource(
  String source,
  String canonicalTarget, {
  required double beatsPerBar,
}) {
  final targetLower = canonicalTarget.trim().toLowerCase();
  if (targetLower.isEmpty) return const <AutomationPointData>[];
  final bodySpan = _findSongBodyCharSpan(source);
  if (bodySpan == null) return const <AutomationPointData>[];
  final body = source.substring(bodySpan.$1, bodySpan.$2);
  for (final rawLine in body.split('\n')) {
    final clean = _stripLineComment(rawLine).trim();
    if (clean.isEmpty || !clean.contains(':')) continue;
    final tokens = _splitWhitespaceTokens(clean);
    if (tokens.length < 2 || tokens.first.toLowerCase() != targetLower) {
      continue;
    }
    final points = <AutomationPointData>[];
    var idx = 1;
    while (idx < tokens.length) {
      final tok = tokens[idx];
      String posPart;
      String? inlineVal;
      final colonIdx = tok.indexOf(':');
      if (colonIdx >= 0) {
        posPart = tok.substring(0, colonIdx);
        final rem = tok.substring(colonIdx + 1);
        if (rem.isNotEmpty) inlineVal = rem;
        idx++;
      } else if (idx + 1 < tokens.length && tokens[idx + 1].startsWith(':')) {
        posPart = tok;
        final rem = tokens[idx + 1].substring(1);
        if (rem.isNotEmpty) inlineVal = rem;
        idx += 2;
      } else {
        idx++;
        continue;
      }
      final valTok = inlineVal ?? (idx < tokens.length ? tokens[idx++] : null);
      if (valTok == null) break;
      String curveTag = AutomationSpecCurveTag.smooth.tag;
      if (idx < tokens.length &&
          tokens[idx].startsWith('#') &&
          !tokens[idx].contains(':')) {
        curveTag = AutomationSpecCurveTag.fromRaw(tokens[idx]).tag;
        idx++;
      }
      final beat = _parseSongPosTokenToBeat(posPart, beatsPerBar);
      final domainVal = _parseAutomationValueToken(valTok);
      if (beat != null && domainVal != null) {
        points.add(
          AutomationPointData(
            beat: beat,
            value: domainVal,
            curveType: curveTag,
          ),
        );
      }
    }
    points.sort(
      (AutomationPointData a, AutomationPointData b) =>
          a.beat.compareTo(b.beat),
    );
    return points;
  }
  return const <AutomationPointData>[];
}
