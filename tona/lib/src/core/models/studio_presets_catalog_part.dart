part of 'studio_collab_models.dart';

/// Origin/category of a song preset or example shown in the Studio library.
enum TonaPresetSourceKind {
  starter('Templates'),
  example('Examples'),
  visual('Visuals'),
  suite('Suite'),
  userSaved('Saved');

  const TonaPresetSourceKind(this.filterLabel);

  /// Human-readable filter chip label.
  final String filterLabel;

  /// Resolves a catalog category string into a strongly-typed [TonaPresetSourceKind].
  static TonaPresetSourceKind fromCatalogCategory(String raw) {
    return switch (raw.trim().toLowerCase()) {
      'visuals' || 'visual' || 'gpu visuals' => TonaPresetSourceKind.visual,
      'suite' || 'prometheus lattice' => TonaPresetSourceKind.suite,
      'saved' || 'user' || 'user saved' => TonaPresetSourceKind.userSaved,
      'examples' || 'example' => TonaPresetSourceKind.example,
      _ => TonaPresetSourceKind.starter,
    };
  }
}

/// Song composition preset, repository example, or user-saved song template.
@immutable
class TonaPresetEntry {
  const TonaPresetEntry({
    required this.id,
    required this.name,
    required this.genre,
    required this.bpm,
    required this.description,
    required this.code,
    this.sourceKind = TonaPresetSourceKind.starter,
    this.relPath = '',
    this.workspaceFiles = const <String, String>{},
  });

  static double? _extractBpmFromCode(String code) {
    for (final rawLine in code.split('\n')) {
      final t = rawLine.trimLeft();
      if (t.length > 4 && t.substring(0, 3).toLowerCase() == 'bpm') {
        int i = 3;
        while (i < t.length &&
            (t.codeUnitAt(i) == 0x20 || t.codeUnitAt(i) == 0x09)) {
          i++;
        }
        if (i < t.length && t.codeUnitAt(i) == 0x3A) {
          i++;
          while (i < t.length &&
              (t.codeUnitAt(i) == 0x20 || t.codeUnitAt(i) == 0x09)) {
            i++;
          }
          final start = i;
          while (i < t.length &&
              ((t.codeUnitAt(i) >= 0x30 && t.codeUnitAt(i) <= 0x39) ||
                  t.codeUnitAt(i) == 0x2E)) {
            i++;
          }
          while (i > start && t.codeUnitAt(i - 1) == 0x2E) {
            i--;
          }
          if (i > start) return double.tryParse(t.substring(start, i));
        }
      }
    }
    return null;
  }

  static Map<String, String> _parseWorkspaceFiles(
    Object? rawMap, {
    Map<String, String>? sharedFiles,
  }) {
    if (rawMap is! Map<Object?, Object?>) return const <String, String>{};
    final out = <String, String>{};
    for (final MapEntry<Object?, Object?> entry in rawMap.entries) {
      final key = entry.key?.toString().trim() ?? '';
      final val = entry.value?.toString() ?? '';
      if (key.isEmpty) continue;
      if (sharedFiles != null) {
        final resolved = sharedFiles[val];
        if (resolved != null) {
          out[key] = resolved;
        }
      } else if (val.isNotEmpty) {
        out[key] = val;
      }
    }
    return out.isEmpty
        ? const <String, String>{}
        : Map<String, String>.unmodifiable(out);
  }

  factory TonaPresetEntry.fromJson(
    Map<String, dynamic> json, {
    TonaPresetSourceKind defaultSourceKind = TonaPresetSourceKind.starter,
    Map<String, String>? sharedFiles,
  }) {
    final code = (json['code'] as String?) ?? '';
    final explicitBpm = (json['bpm'] as num?)?.toDouble();
    final matchedBpm = explicitBpm == null ? _extractBpmFromCode(code) : null;
    final rawCategory = (json['category'] as String?)?.trim() ?? '';
    final sourceKind =
        rawCategory.isNotEmpty
            ? TonaPresetSourceKind.fromCatalogCategory(rawCategory)
            : defaultSourceKind;
    final directWs = _parseWorkspaceFiles(json['workspace_files']);
    final refWs =
        directWs.isEmpty && sharedFiles != null
            ? _parseWorkspaceFiles(
              json['workspace_file_refs'],
              sharedFiles: sharedFiles,
            )
            : const <String, String>{};
    return TonaPresetEntry(
      id: (json['id'] as String?) ?? '',
      name: (json['name'] as String?) ?? 'Preset',
      genre:
          (json['genre'] as String?) ??
          (rawCategory.isNotEmpty ? rawCategory : 'Electronic'),
      bpm: explicitBpm ?? matchedBpm ?? 128.0,
      description: (json['description'] as String?) ?? '',
      code: code,
      sourceKind: sourceKind,
      relPath: (json['rel_path'] as String?) ?? '',
      workspaceFiles: directWs.isNotEmpty ? directWs : refWs,
    );
  }

  final String id;
  final String name;
  final String genre;
  final double bpm;
  final String description;
  final String code;
  final TonaPresetSourceKind sourceKind;
  final String relPath;
  final Map<String, String> workspaceFiles;

  bool get isUserSaved => sourceKind == TonaPresetSourceKind.userSaved;
  bool get isMultiFile => workspaceFiles.isNotEmpty;
}

/// What an embedded `tonalang::stdlib` catalog entry instantiates.
enum StdlibEntryKind {
  instrument('instrument'),
  fxChain('fx_chain'),
  kit('kit'),
  pattern('pattern');

  const StdlibEntryKind(this.wireValue);
  final String wireValue;

  static StdlibEntryKind fromWire(String raw) {
    final lower = raw.trim().toLowerCase();
    for (final kind in StdlibEntryKind.values) {
      if (kind.wireValue == lower) return kind;
    }
    return StdlibEntryKind.instrument;
  }
}

/// Embedded standard-library sound, FX chain, kit, or pattern definition (`tonalang::stdlib::catalog()`).
@immutable
class StdlibCatalogEntry {
  const StdlibCatalogEntry({
    required this.name,
    required this.kind,
    required this.group,
    required this.topic,
    required this.summary,
    this.aliases = const <String>[],
  });

  factory StdlibCatalogEntry.fromJson(Map<String, dynamic> json) {
    final rawAliases = (json['aliases'] as List<dynamic>?) ?? const <dynamic>[];
    return StdlibCatalogEntry(
      name: ((json['name'] as String?) ?? '').trim(),
      kind: StdlibEntryKind.fromWire((json['kind'] as String?) ?? ''),
      group: ((json['group'] as String?) ?? '').trim().toLowerCase(),
      topic: ((json['topic'] as String?) ?? '').trim().toLowerCase(),
      summary: ((json['summary'] as String?) ?? '').trim(),
      aliases: List<String>.unmodifiable(
        rawAliases.map((e) => e.toString().trim()).where((s) => s.isNotEmpty),
      ),
    );
  }

  final String name;
  final StdlibEntryKind kind;
  final String group;
  final String topic;
  final String summary;
  final List<String> aliases;
}
