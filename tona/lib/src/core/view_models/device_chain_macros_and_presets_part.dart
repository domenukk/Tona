part of 'device_chain_view_model.dart';

/// Persisted user device preset record hydrated across reload (`M39.5`).
@immutable
class PersistedUserDevicePresetEntry {
  const PersistedUserDevicePresetEntry({
    required this.name,
    required this.deviceType,
    required this.args,
    this.category = 'User',
    this.description = 'User saved preset',
  });

  factory PersistedUserDevicePresetEntry.fromJson(Map<String, dynamic> json) =>
      PersistedUserDevicePresetEntry(
        name: (json['name'] as String?) ?? '',
        deviceType: (json['device_type'] as String?) ?? '',
        args: (json['args'] as String?) ?? '',
        category: (json['category'] as String?) ?? 'User',
        description: (json['description'] as String?) ?? 'User saved preset',
      );

  final String name, deviceType, args, category, description;

  Map<String, dynamic> toJson() => <String, dynamic>{
    'name': name,
    'device_type': deviceType,
    'args': args,
    'category': category,
    'description': description,
  };
}

/// Single target mapping (`<target>: <min>..<max>`) inside a user `macro` definition.
@immutable
class UserMacroMapping {
  const UserMacroMapping({
    required this.target,
    required this.minExpr,
    required this.maxExpr,
  });

  final String target, minExpr, maxExpr;

  Map<String, dynamic> toJson() => <String, dynamic>{
    'target': target,
    'min': minExpr,
    'max': maxExpr,
  };
}

/// Canonical user performance `macro` (`macro <name> = <val> { ... }`) (`M39.5`).
@immutable
class UserMacroEntry {
  const UserMacroEntry({
    required this.name,
    required this.value,
    required this.mappings,
  });

  final String name;
  final double value;
  final List<UserMacroMapping> mappings;

  UserMacroEntry copyWith({
    String? name,
    double? value,
    List<UserMacroMapping>? mappings,
  }) => UserMacroEntry(
    name: name ?? this.name,
    value: value ?? this.value,
    mappings: mappings ?? this.mappings,
  );
}

List<UserMacroEntry> _parseUserMacrosFromSource(String sourceCode) {
  final out = <UserMacroEntry>[];
  for (final String rawLine in sourceCode.split('\n')) {
    final line = rawLine.trim();
    if (!line.startsWith('macro ')) continue;
    final rest = line.substring(6);
    final eqIdx = rest.indexOf('=');
    if (eqIdx <= 0) continue;
    final name = rest.substring(0, eqIdx).trim();
    final rhs = rest.substring(eqIdx + 1);
    final openIdx = rhs.indexOf('{');
    final closeIdx = rhs.lastIndexOf('}');
    if (name.isEmpty || openIdx < 0 || closeIdx <= openIdx) continue;
    final valStr = rhs.substring(0, openIdx).trim();
    final parsedVal = (double.tryParse(valStr) ?? 0.5).clamp(0.0, 1.0);
    final body = rhs.substring(openIdx + 1, closeIdx);
    final mappings = <UserMacroMapping>[];
    for (final String entry in body.split(',')) {
      final colonIdx = entry.indexOf(':');
      if (colonIdx <= 0) continue;
      final target = entry.substring(0, colonIdx).trim();
      final rangeStr = entry.substring(colonIdx + 1).trim();
      final dotsIdx = rangeStr.indexOf('..');
      if (dotsIdx <= 0) continue;
      final lo = rangeStr.substring(0, dotsIdx).trim();
      final hi = rangeStr.substring(dotsIdx + 2).trim();
      if (target.isNotEmpty && lo.isNotEmpty && hi.isNotEmpty) {
        mappings.add(
          UserMacroMapping(target: target, minExpr: lo, maxExpr: hi),
        );
      }
    }
    out.add(UserMacroEntry(name: name, value: parsedVal, mappings: mappings));
  }
  return out;
}

Map<String, List<PersistedUserDevicePresetEntry>>? _decodeUserDevicePresetsJson(
  String preferencesJson,
) {
  if (preferencesJson.trim().isEmpty) return null;
  try {
    final decoded = jsonDecode(preferencesJson);
    if (decoded is! Map<String, dynamic>) return null;
    final rawList = decoded['user_device_presets'];
    if (rawList is! List<dynamic>) return null;
    final grouped = <String, List<PersistedUserDevicePresetEntry>>{};
    for (final Object? item in rawList) {
      if (item is Map<String, dynamic>) {
        final entry = PersistedUserDevicePresetEntry.fromJson(item);
        if (entry.name.isNotEmpty && entry.deviceType.isNotEmpty) {
          final bucket = entry.deviceType.trim().toLowerCase();
          grouped
              .putIfAbsent(bucket, () => <PersistedUserDevicePresetEntry>[])
              .add(entry);
        }
      }
    }
    return grouped;
  } catch (err) {
    debugPrint('[DeviceChainViewModel] Failed to parse user presets: $err');
    return null;
  }
}
