import 'dart:io';

import 'package:flutter/services.dart';

/// Dynamically resolves candidate paths for a font file inside the active
/// Flutter SDK's `cache/artifacts/material_fonts` directory (`FLUTTER_ROOT`,
/// `Platform.resolvedExecutable` parent hierarchy, `PATH`, and `HOME` /
/// `USERPROFILE`) with zero hardcoded user/host paths.
List<String> resolveFlutterMaterialFontCandidates(List<String> fileNames) {
  final candidates = <String>[];
  final dirs = <String>[];

  final flutterRoot = Platform.environment['FLUTTER_ROOT'];
  if (flutterRoot != null && flutterRoot.isNotEmpty) {
    dirs.add('$flutterRoot/bin/cache/artifacts/material_fonts');
  }

  Directory current = File(Platform.resolvedExecutable).parent;
  for (int depth = 0; depth < 8; depth++) {
    dirs.add('${current.path}/artifacts/material_fonts');
    dirs.add('${current.path}/cache/artifacts/material_fonts');
    dirs.add('${current.path}/bin/cache/artifacts/material_fonts');
    final parent = current.parent;
    if (parent.path == current.path) {
      break;
    }
    current = parent;
  }

  final pathEnv = Platform.environment['PATH'] ?? '';
  for (final dir in pathEnv.split(Platform.isWindows ? ';' : ':')) {
    if (dir.isNotEmpty) {
      dirs.add('$dir/cache/artifacts/material_fonts');
    }
  }

  final home =
      Platform.environment['HOME'] ?? Platform.environment['USERPROFILE'];
  if (home != null && home.isNotEmpty) {
    dirs.add('$home/.local/share/flutter/bin/cache/artifacts/material_fonts');
  }

  for (final dir in dirs) {
    for (final name in fileNames) {
      candidates.add('$dir/$name');
    }
  }
  return candidates;
}

/// Dynamically resolves candidate paths for `MaterialIcons-Regular.otf` from
/// the active Flutter SDK with zero hardcoded user/host paths.
List<String> resolveMaterialIconsFontCandidates() =>
    resolveFlutterMaterialFontCandidates(const <String>[
      'MaterialIcons-Regular.otf',
      'materialicons-regular.otf',
    ]);

List<String> _resolveSystemSansFontCandidates() {
  final candidates = <String>[
    '/usr/share/fonts/truetype/roboto/unhinted/RobotoTTF/Roboto-Regular.ttf',
    '/usr/share/fonts/truetype/roboto/hinted/Roboto-Regular.ttf',
    ...resolveFlutterMaterialFontCandidates(const <String>[
      'Roboto-Regular.ttf',
      'roboto-regular.ttf',
    ]),
    '/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf',
    '/System/Library/Fonts/Supplemental/Arial.ttf',
  ];
  final winDir =
      Platform.environment['WINDIR'] ?? Platform.environment['SystemRoot'];
  if (winDir != null && winDir.isNotEmpty) {
    candidates.add('$winDir/Fonts/segoeui.ttf');
    candidates.add('$winDir/Fonts/arial.ttf');
  }
  return candidates;
}

List<String> _resolveMonoFontCandidates() {
  final candidates = <String>[
    'assets/fonts/RobotoMono-Regular.ttf',
    'tona/assets/fonts/RobotoMono-Regular.ttf',
    '../assets/fonts/NotoSansMono-Regular.ttf',
    '/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf',
    '/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf',
    '/System/Library/Fonts/Supplemental/Courier New.ttf',
  ];
  final winDir =
      Platform.environment['WINDIR'] ?? Platform.environment['SystemRoot'];
  if (winDir != null && winDir.isNotEmpty) {
    candidates.add('$winDir/Fonts/consola.ttf');
  }
  return candidates;
}

bool _testFontsLoaded = false;

/// Loads `Roboto`, `RobotoMono`, `monospace`, and SDK `MaterialIcons` fonts once
/// per Flutter test isolate so golden screenshots and widget tests render crisp
/// typography and icons across Linux, macOS, and Windows without falling back
/// to Flutter's blocky Ahem test font.
Future<void> loadRealTestFonts() async {
  if (_testFontsLoaded) {
    return;
  }
  _testFontsLoaded = true;
  final monoCandidates = _resolveMonoFontCandidates();
  final fontCandidates = <String, List<String>>{
    'Roboto': _resolveSystemSansFontCandidates(),
    'RobotoMono': monoCandidates,
    'monospace': monoCandidates,
    'MaterialIcons': resolveMaterialIconsFontCandidates(),
  };

  for (final entry in fontCandidates.entries) {
    for (final path in entry.value) {
      final file = File(path);
      if (file.existsSync()) {
        final bytes = file.readAsBytesSync();
        final loader = FontLoader(entry.key)
          ..addFont(Future<ByteData>.value(ByteData.sublistView(bytes)));
        await loader.load();
        break;
      }
    }
  }
}
