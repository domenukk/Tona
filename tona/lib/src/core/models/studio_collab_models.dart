import 'dart:convert' show jsonDecode;
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show debugPrint;
import 'package:meta/meta.dart';

import 'studio_models.dart';

export 'studio_bridge_events.dart';

part 'studio_document_lens_part.dart';
part 'studio_presets_catalog_part.dart';
part 'studio_telemetry_part.dart';

/// Song section lens (`SectionLens` in `crates/tonalang/src/lens/arrangement_and_fx.rs`).
@immutable
class SectionLens {
  const SectionLens({
    required this.sectionIndex,
    required this.name,
    required this.startBeat,
    required this.durationBeats,
    required this.activeInstruments,
    required this.statementSpan,
    required this.durationSpan,
  });

  factory SectionLens.fromJson(Map<String, dynamic> json) {
    final rawInst =
        (json['active_instruments'] as List<dynamic>?) ?? const <dynamic>[];
    return SectionLens(
      sectionIndex: (json['section_index'] as num?)?.toInt() ?? 0,
      name: (json['name'] as String?) ?? 'Section',
      startBeat: (json['start_beat'] as num?)?.toDouble() ?? 0.0,
      durationBeats: (json['duration_beats'] as num?)?.toDouble() ?? 16.0,
      activeInstruments: rawInst
          .map((Object? e) => e.toString())
          .toList(growable: false),
      statementSpan: SourceByteSpan.fromJson(
        (json['statement_span'] as Map<String, dynamic>?) ??
            const <String, dynamic>{},
      ),
      durationSpan:
          json['duration_span'] is Map<String, dynamic>
              ? SourceByteSpan.fromJson(
                json['duration_span'] as Map<String, dynamic>,
              )
              : null,
    );
  }

  final int sectionIndex;
  final String name;
  final double startBeat;
  final double durationBeats;
  final List<String> activeInstruments;
  final SourceByteSpan statementSpan;
  final SourceByteSpan? durationSpan;
}

/// Single effect hop in an instrument's routing chain (`ChainedEffectLens`).
@immutable
class ChainedEffectLens {
  const ChainedEffectLens({
    required this.effectId,
    required this.moduleType,
    required this.hopSpan,
  });

  factory ChainedEffectLens.fromJson(Map<String, dynamic> json) {
    return ChainedEffectLens(
      effectId: (json['effect_id'] as String?) ?? '',
      moduleType: (json['module_type'] as String?) ?? 'Effect',
      hopSpan: SourceByteSpan.fromJson(
        (json['hop_span'] as Map<String, dynamic>?) ??
            const <String, dynamic>{},
      ),
    );
  }

  final String effectId;
  final String moduleType;
  final SourceByteSpan hopSpan;
}

/// Declared instrument and its live signal routing chain (`InstrumentRoutingLens`).
@immutable
class InstrumentRoutingLens {
  const InstrumentRoutingLens({
    required this.instrumentId,
    required this.moduleType,
    required this.declarationSpan,
    required this.pipeSpan,
    required this.effects,
  });

  factory InstrumentRoutingLens.fromJson(Map<String, dynamic> json) {
    final rawFx = (json['effects'] as List<dynamic>?) ?? const <dynamic>[];
    return InstrumentRoutingLens(
      instrumentId: (json['instrument_id'] as String?) ?? '',
      moduleType: (json['module_type'] as String?) ?? 'PolySynth',
      declarationSpan: SourceByteSpan.fromJson(
        (json['declaration_span'] as Map<String, dynamic>?) ??
            const <String, dynamic>{},
      ),
      pipeSpan:
          json['pipe_span'] is Map<String, dynamic>
              ? SourceByteSpan.fromJson(
                json['pipe_span'] as Map<String, dynamic>,
              )
              : null,
      effects: rawFx
          .whereType<Map<String, dynamic>>()
          .map(ChainedEffectLens.fromJson)
          .toList(growable: false),
    );
  }

  final String instrumentId;
  final String moduleType;
  final SourceByteSpan declarationSpan;
  final SourceByteSpan? pipeSpan;
  final List<ChainedEffectLens> effects;
}

/// Parameter descriptor from `ModuleRegistry` (`ModuleParameterSpec`).
@immutable
class ModuleParameterSpec {
  const ModuleParameterSpec({
    required this.name,
    required this.defaultValue,
    required this.minValue,
    required this.maxValue,
    required this.unit,
    this.aliases = const <String>[],
    this.enumTags = const <String>[],
    this.isBool = false,
    this.isPath = false,
  });

  factory ModuleParameterSpec.fromJson(Map<String, dynamic> json) {
    final rawAliases = (json['aliases'] as List<dynamic>?) ?? const <dynamic>[];
    final rawEnumTags =
        (json['enum_tags'] as List<dynamic>?) ?? const <dynamic>[];
    return ModuleParameterSpec(
      name: (json['name'] as String?) ?? '',
      defaultValue: (json['default_value'] as num?)?.toDouble() ?? 0.5,
      minValue: (json['min_value'] as num?)?.toDouble() ?? 0.0,
      maxValue: (json['max_value'] as num?)?.toDouble() ?? 1.0,
      unit: (json['unit'] as String?) ?? '',
      aliases: rawAliases
          .map((Object? e) => e.toString())
          .toList(growable: false),
      enumTags: rawEnumTags
          .map((Object? e) => e.toString())
          .toList(growable: false),
      isBool: (json['is_bool'] as bool?) ?? false,
      isPath: (json['is_path'] as bool?) ?? false,
    );
  }

  final String name;
  final double defaultValue;
  final double minValue;
  final double maxValue;
  final String unit;
  final List<String> aliases;
  final List<String> enumTags;
  final bool isBool;
  final bool isPath;
}

/// Catalog entry for one of the 157 DSP modules in `ModuleRegistry` (`ModuleCatalogEntry`).
@immutable
class ModuleCatalogEntry {
  const ModuleCatalogEntry({
    required this.canonicalName,
    required this.category,
    required this.description,
    required this.aliases,
    required this.parameters,
    this.macroParameters = const <String>[],
  });

  factory ModuleCatalogEntry.fromJson(Map<String, dynamic> json) {
    final rawAliases = (json['aliases'] as List<dynamic>?) ?? const <dynamic>[];
    final rawParams =
        (json['parameters'] as List<dynamic>?) ?? const <dynamic>[];
    final rawMacroParams =
        (json['macro_parameters'] as List<dynamic>?) ?? const <dynamic>[];
    return ModuleCatalogEntry(
      canonicalName: (json['canonical_name'] as String?) ?? '',
      category: (json['category'] as String?) ?? 'Effect',
      description: (json['description'] as String?) ?? '',
      aliases: rawAliases
          .map((Object? e) => e.toString())
          .toList(growable: false),
      parameters: rawParams
          .whereType<Map<String, dynamic>>()
          .map(ModuleParameterSpec.fromJson)
          .toList(growable: false),
      macroParameters: rawMacroParams
          .map((Object? e) => e.toString())
          .toList(growable: false),
    );
  }

  final String canonicalName;
  final String category;
  final String description;
  final List<String> aliases;
  final List<ModuleParameterSpec> parameters;
  final List<String> macroParameters;

  bool get isInstrument =>
      category == 'Synth' || category == 'Drum' || category == 'Modulator';
}

/// Touch-friendly autocomplete item (`CompletionItem` in `crates/tonalang/src/types/graph.rs`).
@immutable
class TouchCompletionItem {
  const TouchCompletionItem({
    required this.label,
    required this.kind,
    required this.detail,
  });

  factory TouchCompletionItem.fromJson(Map<String, dynamic> json) {
    return TouchCompletionItem(
      label: (json['label'] as String?) ?? '',
      kind: (json['kind'] as String?) ?? 'keyword',
      detail: (json['detail'] as String?) ?? '',
    );
  }

  final String label;
  final String kind;
  final String detail;
}

/// Compiler diagnostic (`Diagnostic` in `crates/tonalang/src/types.rs`).
@immutable
class TonaDiagnostic {
  const TonaDiagnostic({
    required this.message,
    required this.line,
    required this.column,
    required this.severity,
    required this.suggestion,
    this.code,
    this.help,
  });

  factory TonaDiagnostic.fromJson(Map<String, dynamic> json) {
    return TonaDiagnostic(
      message: (json['message'] as String?) ?? '',
      line: (json['line'] as num?)?.toInt() ?? 1,
      column:
          (json['column'] as num?)?.toInt() ??
          (json['col'] as num?)?.toInt() ??
          1,
      severity: (json['severity'] as String?) ?? 'error',
      suggestion: json['suggestion'] as String?,
      code: json['code'] as String?,
      help: json['help'] as String?,
    );
  }

  final String message;
  final int line;
  final int column;
  final String severity;
  final String? suggestion;
  final String? code;
  final String? help;

  bool get isError => severity.toLowerCase() == 'error';

  DiagnosticCodeKind get codeKind =>
      DiagnosticCodeKind.fromWire(code, message: message);
}

/// Typed peer focus target kind matching Rust's `PeerFocus` enum (`M13.7`).
enum PeerFocusKind {
  lane('lane'),
  device('device'),
  param('param'),
  clip('clip'),
  section('section'),
  patternStep('pattern_step');

  const PeerFocusKind(this.wireValue);
  final String wireValue;

  static PeerFocusKind? tryFromWire(String? raw) {
    if (raw == null) return null;
    final clean = raw.trim().toLowerCase();
    for (final kind in PeerFocusKind.values) {
      if (kind.wireValue == clean || kind.name.toLowerCase() == clean) {
        return kind;
      }
    }
    return null;
  }
}

/// Typed UI/workspace element focus carried in [EphemeralPeerPresenceFrame] (`M13.7`).
@immutable
class PeerFocusState {
  const PeerFocusState({
    required this.kind,
    this.track,
    this.slot,
    this.name,
    this.startBeat,
    this.tag,
    this.section,
    this.step,
  });

  const PeerFocusState.lane(String this.track)
    : kind = PeerFocusKind.lane,
      slot = null,
      name = null,
      startBeat = null,
      tag = null,
      section = null,
      step = null;

  const PeerFocusState.device(String this.track, int this.slot)
    : kind = PeerFocusKind.device,
      name = null,
      startBeat = null,
      tag = null,
      section = null,
      step = null;

  const PeerFocusState.param(String this.track, int this.slot, String this.name)
    : kind = PeerFocusKind.param,
      startBeat = null,
      tag = null,
      section = null,
      step = null;

  const PeerFocusState.clip(String this.track, double this.startBeat)
    : kind = PeerFocusKind.clip,
      slot = null,
      name = null,
      tag = null,
      section = null,
      step = null;

  const PeerFocusState.section(String this.tag)
    : kind = PeerFocusKind.section,
      track = null,
      slot = null,
      name = null,
      startBeat = null,
      section = null,
      step = null;

  const PeerFocusState.patternStep(
    String this.track,
    String this.section,
    int this.step,
  ) : kind = PeerFocusKind.patternStep,
      slot = null,
      name = null,
      startBeat = null,
      tag = null;

  factory PeerFocusState.fromJson(Map<String, dynamic> json) {
    final parsedKind =
        PeerFocusKind.tryFromWire(json['kind'] as String?) ??
        PeerFocusKind.lane;
    return PeerFocusState(
      kind: parsedKind,
      track: json['track'] as String?,
      slot: (json['slot'] as num?)?.toInt(),
      name: json['name'] as String?,
      startBeat: (json['start_beat'] as num?)?.toDouble(),
      tag: json['tag'] as String?,
      section: json['section'] as String?,
      step: (json['step'] as num?)?.toInt(),
    );
  }

  static PeerFocusState? tryFromJson(Object? raw) {
    if (raw is! Map<String, dynamic>) return null;
    final kind = PeerFocusKind.tryFromWire(raw['kind'] as String?);
    if (kind == null) return null;
    return PeerFocusState.fromJson(raw);
  }

  final PeerFocusKind kind;
  final String? track;
  final int? slot;
  final String? name;
  final double? startBeat;
  final String? tag;
  final String? section;
  final int? step;

  Map<String, dynamic> toJson() => <String, dynamic>{
    'kind': kind.wireValue,
    if (track != null) 'track': track,
    if (slot != null) 'slot': slot,
    if (name != null) 'name': name,
    if (startBeat != null) 'start_beat': startBeat,
    if (tag != null) 'tag': tag,
    if (section != null) 'section': section,
    if (step != null) 'step': step,
  };

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      (other is PeerFocusState &&
          other.kind == kind &&
          other.track == track &&
          other.slot == slot &&
          other.name == name &&
          other.startBeat == startBeat &&
          other.tag == tag &&
          other.section == section &&
          other.step == step);

  @override
  int get hashCode =>
      Object.hash(kind, track, slot, name, startBeat, tag, section, step);
}
