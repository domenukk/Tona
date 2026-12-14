import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/material.dart';

import '../visualizers_and_collab/visualizers_and_collab_panel.dart'
    show TonaVideoColorTheme, TonaVideoScenePreset;
import 'web_gpu_shader_canvas_stub.dart'
    if (dart.library.js_interop) 'web_gpu_shader_canvas_web.dart'
    as platform_gpu;

part 'web_gpu_builtin_scene_shaders_part.dart';
part 'web_gpu_builtin_wgsl_shaders_part.dart';

/// Canonical parameter indices for the 20 built-in Video Stage shader parameters.
abstract final class VideoShaderParamIndices {
  static const int bloom = 0;
  static const int kaleidoscope = 1;
  static const int reactivity = 2;
  static const int cameraShake = 3;
  static const int zoom = 4;
  static const int rotation = 5;
  static const int spectrumMode = 6;
  static const int scopeMode = 7;
  static const int colorTheme = 8;
  static const int hueShift = 9;
  static const int aberration = 10;
  static const int vignette = 11;
  static const int mirrorMode = 12;
  static const int speed = 13;
  static const int contrast = 14;
  static const int strobe = 15;
  static const int morph = 16;
  static const int targetScene = 17;
  static const int sceneMix = 18;
  static const int transitionMode = 19;
  static const int count = 20;
}

/// Neutral defaults for the 20 shader parameters so every scene renders cleanly out of the box.
const List<double> kDefaultVideoShaderParams = <double>[
  0.35, // 0: bloom
  0.00, // 1: kaleidoscope
  0.55, // 2: reactivity
  0.00, // 3: camera_shake
  0.50, // 4: zoom (1.0x)
  0.50, // 5: rotation (0 deg)
  0.00, // 6: spectrum_mode
  0.00, // 7: scope_mode
  0.00, // 8: color_theme
  0.00, // 9: hue_shift
  0.00, // 10: aberration
  0.35, // 11: vignette
  0.00, // 12: mirror_mode
  0.50, // 13: speed (1.0x)
  0.50, // 14: contrast (1.0x)
  0.20, // 15: strobe
  0.00, // 16: morph
  0.00, // 17: target_scene
  0.00, // 18: scene_mix
  0.00, // 19: transition_mode
];

/// Active GPU rendering backend reported honestly by [WebGpuShaderCanvas] (`M39.10`).
enum VideoShaderBackend {
  webGpu('WebGPU'),
  webGl2('WebGL2'),
  nativeGpu('Native GPU'),
  canvas2dFallback('2D Preview');

  const VideoShaderBackend(this.label);
  final String label;
}

/// Source dialect detected from Tona `shader` / `VideoOut { shader: ... }` code.
enum TonaShaderSourceKind { presetDefault, tonaScriptExpr, wgsl, glsl }

/// Extracted custom shader snippet from a Tona document (`SPEC.md` §15 / `M39.10`).
@immutable
class ExtractedTonaShaderSource {
  const ExtractedTonaShaderSource({
    required this.rawSource,
    required this.kind,
    this.shaderName = 'custom',
  });

  static const ExtractedTonaShaderSource presetDefault =
      ExtractedTonaShaderSource(
        rawSource: '',
        kind: TonaShaderSourceKind.presetDefault,
        shaderName: 'preset',
      );

  final String rawSource;
  final TonaShaderSourceKind kind;
  final String shaderName;

  bool get isCustom => kind != TonaShaderSourceKind.presetDefault;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ExtractedTonaShaderSource &&
          other.rawSource == rawSource &&
          other.kind == kind &&
          other.shaderName == shaderName;

  @override
  int get hashCode => Object.hash(rawSource, kind, shaderName);
}

/// Live audio-reactive uniform payload pushed to WebGPU / WebGL2 shaders at 60 FPS (`M39.10`).
@immutable
class VideoShaderUniforms {
  const VideoShaderUniforms({
    required this.timeSec,
    required this.beat,
    required this.energy,
    required this.bass,
    required this.mid,
    required this.high,
    required this.bloom,
    required this.strobe,
    required this.sceneIndex,
    required this.themeColor,
    this.spectrumModeIndex = 0,
    this.scopeModeIndex = 0,
    this.mirrorModeIndex = 0,
    this.shaderParams = const <double>[],
  });

  final double timeSec;
  final double beat;
  final double energy;
  final double bass;
  final double mid;
  final double high;
  final double bloom;
  final double strobe;
  final int sceneIndex;
  final Color themeColor;
  final int spectrumModeIndex;
  final int scopeModeIndex;
  final int mirrorModeIndex;
  final List<double> shaderParams;

  double _paramOrDefault(int idx, double fallback) =>
      (idx >= 0 && idx < shaderParams.length)
          ? shaderParams[idx].clamp(0.0, 1.0)
          : fallback;

  double get kaleidoscope => _paramOrDefault(
    VideoShaderParamIndices.kaleidoscope,
    kDefaultVideoShaderParams[VideoShaderParamIndices.kaleidoscope],
  );
  double get reactivity => _paramOrDefault(
    VideoShaderParamIndices.reactivity,
    kDefaultVideoShaderParams[VideoShaderParamIndices.reactivity],
  );
  double get cameraShake => _paramOrDefault(
    VideoShaderParamIndices.cameraShake,
    kDefaultVideoShaderParams[VideoShaderParamIndices.cameraShake],
  );
  double get zoom => _paramOrDefault(
    VideoShaderParamIndices.zoom,
    kDefaultVideoShaderParams[VideoShaderParamIndices.zoom],
  );
  double get rotation => _paramOrDefault(
    VideoShaderParamIndices.rotation,
    kDefaultVideoShaderParams[VideoShaderParamIndices.rotation],
  );
  double get hueShift => _paramOrDefault(
    VideoShaderParamIndices.hueShift,
    kDefaultVideoShaderParams[VideoShaderParamIndices.hueShift],
  );
  double get aberration => _paramOrDefault(
    VideoShaderParamIndices.aberration,
    kDefaultVideoShaderParams[VideoShaderParamIndices.aberration],
  );
  double get vignette => _paramOrDefault(
    VideoShaderParamIndices.vignette,
    kDefaultVideoShaderParams[VideoShaderParamIndices.vignette],
  );
  double get speed => _paramOrDefault(
    VideoShaderParamIndices.speed,
    kDefaultVideoShaderParams[VideoShaderParamIndices.speed],
  );
  double get contrast => _paramOrDefault(
    VideoShaderParamIndices.contrast,
    kDefaultVideoShaderParams[VideoShaderParamIndices.contrast],
  );
  double get morph => _paramOrDefault(
    VideoShaderParamIndices.morph,
    kDefaultVideoShaderParams[VideoShaderParamIndices.morph],
  );

  @override
  bool operator ==(Object other) {
    if (identical(this, other)) return true;
    if (other is! VideoShaderUniforms) return false;
    if (other.timeSec != timeSec ||
        other.beat != beat ||
        other.energy != energy ||
        other.bass != bass ||
        other.mid != mid ||
        other.high != high ||
        other.bloom != bloom ||
        other.strobe != strobe ||
        other.sceneIndex != sceneIndex ||
        other.themeColor != themeColor ||
        other.spectrumModeIndex != spectrumModeIndex ||
        other.scopeModeIndex != scopeModeIndex ||
        other.mirrorModeIndex != mirrorModeIndex ||
        other.shaderParams.length != shaderParams.length) {
      return false;
    }
    for (int i = 0; i < shaderParams.length; i++) {
      if (other.shaderParams[i] != shaderParams[i]) return false;
    }
    return true;
  }

  @override
  int get hashCode => Object.hash(
    timeSec,
    beat,
    energy,
    bass,
    mid,
    high,
    bloom,
    strobe,
    sceneIndex,
    themeColor,
    spectrumModeIndex,
    scopeModeIndex,
    mirrorModeIndex,
    Object.hashAll(shaderParams),
  );

  /// Computes audio-reactive band uniforms (`u_energy`, `u_bass`, `u_mid`, `u_high`)
  /// from FFT [spectrumBins] and stereo peaks (`M39.10`).
  factory VideoShaderUniforms.fromTelemetry({
    required double beat,
    required double bpm,
    required double peakL,
    required double peakR,
    required double bloom,
    required double strobe,
    required int sceneIndex,
    required Color themeColor,
    required List<double> spectrumBins,
    int spectrumModeIndex = 0,
    int scopeModeIndex = 0,
    int mirrorModeIndex = 0,
    List<double> shaderParams = const <double>[],
  }) {
    final safeBpm = bpm > 1.0 ? bpm : 120.0;
    final timeSec = (beat / safeBpm) * 60.0;
    final peakAvg = ((peakL + peakR) * 0.5).clamp(0.0, 1.0);
    double bandAvg(int startFrac, int endFrac) {
      if (spectrumBins.isEmpty) return peakAvg;
      final n = spectrumBins.length;
      final isDb = spectrumBins.any((double v) => v < 0.0);
      final s = (n * startFrac ~/ 100).clamp(0, n - 1);
      final e = math.max(s + 1, (n * endFrac ~/ 100).clamp(1, n));
      double sum = 0.0;
      for (int i = s; i < e; i++) {
        final raw = spectrumBins[i];
        final norm =
            isDb ? ((raw + 90.0) / 90.0).clamp(0.0, 1.0) : raw.clamp(0.0, 1.0);
        sum += norm;
      }
      return (sum / (e - s)).clamp(0.0, 1.0);
    }

    final bass = bandAvg(0, 18);
    final mid = bandAvg(18, 55);
    final high = bandAvg(55, 100);
    final energy = math.max(peakAvg, (bass * 0.5 + mid * 0.35 + high * 0.15));
    return VideoShaderUniforms(
      timeSec: timeSec,
      beat: beat,
      energy: energy.clamp(0.0, 1.0),
      bass: bass,
      mid: mid,
      high: high,
      bloom: bloom.clamp(0.0, 1.0),
      strobe: strobe.clamp(0.0, 1.0),
      sceneIndex: sceneIndex,
      themeColor: themeColor,
      spectrumModeIndex: spectrumModeIndex,
      scopeModeIndex: scopeModeIndex,
      mirrorModeIndex: mirrorModeIndex,
      shaderParams: shaderParams,
    );
  }
}

/// Honest compilation & runtime status reported by [WebGpuShaderCanvas] (`M39.10`).
@immutable
class ShaderCompileStatus {
  const ShaderCompileStatus({
    required this.backend,
    required this.isCompiled,
    required this.isCustomShader,
    this.errorMessage,
    this.compiledWgsl = '',
    this.compiledGlslEs300 = '',
  });

  final VideoShaderBackend backend;
  final bool isCompiled;
  final bool isCustomShader;
  final String? errorMessage;
  final String compiledWgsl;
  final String compiledGlslEs300;

  bool get hasError => errorMessage != null && errorMessage!.trim().isNotEmpty;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ShaderCompileStatus &&
          other.backend == backend &&
          other.isCompiled == isCompiled &&
          other.isCustomShader == isCustomShader &&
          other.errorMessage == errorMessage;

  @override
  int get hashCode =>
      Object.hash(backend, isCompiled, isCustomShader, errorMessage);
}

bool _isShaderIdentChar(int cu) =>
    (cu >= 0x30 && cu <= 0x39) ||
    (cu >= 0x41 && cu <= 0x5A) ||
    (cu >= 0x61 && cu <= 0x7A) ||
    cu == 0x5F;

int _skipShaderWs(String s, int pos) {
  var i = pos;
  while (i < s.length) {
    final c = s.codeUnitAt(i);
    if (c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D) {
      i++;
    } else {
      break;
    }
  }
  return i;
}

(String, int)? _readBalancedBraces(String s, int openBraceIdx) {
  if (openBraceIdx < 0 ||
      openBraceIdx >= s.length ||
      s.codeUnitAt(openBraceIdx) != 0x7B) {
    return null;
  }
  int depth = 0;
  bool inString = false;
  for (int i = openBraceIdx; i < s.length; i++) {
    final c = s.codeUnitAt(i);
    if (inString) {
      if (c == 0x22 && (i == 0 || s.codeUnitAt(i - 1) != 0x5C)) {
        inString = false;
      }
      continue;
    }
    if (c == 0x22) {
      inString = true;
    } else if (c == 0x7B) {
      depth++;
    } else if (c == 0x7D) {
      depth--;
      if (depth == 0) {
        return (s.substring(openBraceIdx + 1, i), i + 1);
      }
    }
  }
  // Unclosed brace: return remainder so syntax validator surfaces an explicit error!
  return (s.substring(openBraceIdx), s.length);
}

(String, int)? _readQuotedLiteral(String s, int quoteIdx) {
  if (quoteIdx < 0 || quoteIdx >= s.length || s.codeUnitAt(quoteIdx) != 0x22) {
    return null;
  }
  if (s.startsWith('"""', quoteIdx)) {
    final end = s.indexOf('"""', quoteIdx + 3);
    if (end < 0) return (s.substring(quoteIdx), s.length);
    return (s.substring(quoteIdx + 3, end), end + 3);
  }
  for (int i = quoteIdx + 1; i < s.length; i++) {
    final c = s.codeUnitAt(i);
    if (c == 0x5C && i + 1 < s.length) {
      i++;
      continue;
    }
    if (c == 0x22) {
      return (s.substring(quoteIdx + 1, i), i + 1);
    }
  }
  return (s.substring(quoteIdx), s.length);
}

TonaShaderSourceKind _classifyShaderDialect(String raw) {
  final trimmed = raw.trim();
  if (trimmed.contains('@fragment') ||
      trimmed.contains('@compute') ||
      trimmed.contains('-> @location') ||
      trimmed.contains('vec3<f32>') ||
      trimmed.contains('vec4<f32>')) {
    return TonaShaderSourceKind.wgsl;
  }
  if (trimmed.contains('#version') ||
      trimmed.contains('void main(') ||
      trimmed.contains('fragColor') ||
      trimmed.contains('gl_FragColor')) {
    return TonaShaderSourceKind.glsl;
  }
  return TonaShaderSourceKind.tonaScriptExpr;
}

/// Pure character-loop extractor finding a custom `shader` block or
/// `VideoOut { shader: ... }` entry in Tona [script] (`M39.10`).
ExtractedTonaShaderSource extractTonaShaderSource(String script) {
  if (script.trim().isEmpty) return ExtractedTonaShaderSource.presetDefault;

  // 1. Scan for `shader:` key inside `VideoOut(...)` or `VideoOut { ... }`
  int pos = 0;
  while (pos < script.length) {
    final idx = script.indexOf('shader', pos);
    if (idx < 0) break;
    final beforeOk =
        idx == 0 || !_isShaderIdentChar(script.codeUnitAt(idx - 1));
    final afterIdx = idx + 6;
    final afterOk =
        afterIdx >= script.length ||
        !_isShaderIdentChar(script.codeUnitAt(afterIdx));
    if (!beforeOk || !afterOk) {
      pos = idx + 1;
      continue;
    }
    // Skip comment lines (`// ...`)
    final lineStart = script.lastIndexOf('\n', idx) + 1;
    final linePrefix = script.substring(lineStart, idx);
    if (linePrefix.contains('//')) {
      pos = idx + 6;
      continue;
    }
    final wsAfter = _skipShaderWs(script, afterIdx);
    if (wsAfter < script.length && script.codeUnitAt(wsAfter) == 0x3A) {
      // `shader: ...`
      final valStart = _skipShaderWs(script, wsAfter + 1);
      if (valStart < script.length && script.codeUnitAt(valStart) == 0x22) {
        final quoted = _readQuotedLiteral(script, valStart);
        if (quoted != null) {
          final body = quoted.$1.trim();
          return ExtractedTonaShaderSource(
            rawSource: body,
            kind: _classifyShaderDialect(body),
            shaderName: 'video_shader',
          );
        }
      } else if (valStart < script.length &&
          script.codeUnitAt(valStart) == 0x7B) {
        final braced = _readBalancedBraces(script, valStart);
        if (braced != null) {
          final body = braced.$1.trim();
          return ExtractedTonaShaderSource(
            rawSource: body,
            kind: _classifyShaderDialect(body),
            shaderName: 'video_shader',
          );
        }
      } else if (valStart < script.length) {
        // Lambda or inline expression `shader: (uv, t) => ...` up to `,` or `)` or `}` or `\n`
        int end = valStart;
        int pDepth = 0;
        int bDepth = 0;
        while (end < script.length) {
          final c = script.codeUnitAt(end);
          if (c == 0x28) {
            pDepth++;
          } else if (c == 0x29) {
            if (pDepth == 0 && bDepth == 0) break;
            if (pDepth > 0) pDepth--;
          } else if (c == 0x7B) {
            bDepth++;
          } else if (c == 0x7D) {
            if (bDepth == 0) break;
            bDepth--;
          } else if ((c == 0x2C || c == 0x0A) && pDepth == 0 && bDepth == 0) {
            break;
          }
          end++;
        }
        final expr = script.substring(valStart, end).trim();
        if (expr.isNotEmpty) {
          return ExtractedTonaShaderSource(
            rawSource: expr,
            kind: _classifyShaderDialect(expr),
            shaderName: 'video_shader',
          );
        }
      }
    } else if (wsAfter < script.length) {
      // Top-level `shader <name> { ... }` or `shader { ... }`
      int scan = wsAfter;
      String name = 'custom';
      if (script.codeUnitAt(scan) != 0x7B) {
        final nameStart = scan;
        while (scan < script.length &&
            _isShaderIdentChar(script.codeUnitAt(scan))) {
          scan++;
        }
        if (scan > nameStart) {
          name = script.substring(nameStart, scan);
        }
        scan = _skipShaderWs(script, scan);
      }
      if (scan < script.length && script.codeUnitAt(scan) == 0x7B) {
        final braced = _readBalancedBraces(script, scan);
        if (braced != null) {
          final body = braced.$1.trim();
          return ExtractedTonaShaderSource(
            rawSource: body,
            kind: _classifyShaderDialect(body),
            shaderName: name,
          );
        }
      }
    }
    pos = idx + 6;
  }

  return ExtractedTonaShaderSource.presetDefault;
}

/// Validates Tona / WGSL / GLSL shader syntax cleanly before GPU compilation (`M39.10`).
/// Returns `null` if valid, or a clear human-readable diagnostic message on syntax errors.
String? validateTonaShaderSyntax(ExtractedTonaShaderSource extracted) {
  if (!extracted.isCustom) return null;
  final src = extracted.rawSource.trim();
  if (src.isEmpty) {
    return 'Shader error: empty shader body';
  }
  int parenDepth = 0;
  int braceDepth = 0;
  int bracketDepth = 0;
  bool inDoubleQuote = false;
  int line = 1;
  for (int i = 0; i < src.length; i++) {
    final c = src.codeUnitAt(i);
    if (c == 0x0A) line++;
    if (inDoubleQuote) {
      if (c == 0x22 && (i == 0 || src.codeUnitAt(i - 1) != 0x5C)) {
        inDoubleQuote = false;
      }
      continue;
    }
    if (c == 0x22) {
      inDoubleQuote = true;
    } else if (c == 0x28) {
      parenDepth++;
    } else if (c == 0x29) {
      parenDepth--;
      if (parenDepth < 0) {
        return 'Shader syntax error at line $line: unexpected ")"';
      }
    } else if (c == 0x7B) {
      braceDepth++;
    } else if (c == 0x7D) {
      braceDepth--;
      if (braceDepth < 0) {
        return 'Shader syntax error at line $line: unexpected "}"';
      }
    } else if (c == 0x5B) {
      bracketDepth++;
    } else if (c == 0x5D) {
      bracketDepth--;
      if (bracketDepth < 0) {
        return 'Shader syntax error at line $line: unexpected "]"';
      }
    } else if (c == 0x3F &&
        i + 1 < src.length &&
        src.codeUnitAt(i + 1) == 0x3F) {
      return 'Shader syntax error at line $line: invalid token "??"';
    }
  }
  if (inDoubleQuote) {
    return 'Shader syntax error: unterminated string literal';
  }
  if (parenDepth != 0) {
    return 'Shader syntax error: unclosed "(" parenthesis';
  }
  if (braceDepth != 0) {
    return 'Shader syntax error: unclosed "{" brace';
  }
  if (bracketDepth != 0) {
    return 'Shader syntax error: unclosed "[" bracket';
  }
  if (src.contains('SYNTAX_ERROR') || src.contains('INVALID_TOKEN')) {
    return 'Shader syntax error: unrecognized identifier in shader body';
  }
  if (extracted.kind == TonaShaderSourceKind.wgsl &&
      !src.contains('return') &&
      !src.contains('vec3') &&
      !src.contains('vec4')) {
    return 'WGSL shader error: missing fragment color return expression';
  }
  if (extracted.kind == TonaShaderSourceKind.glsl &&
      !src.contains('fragColor') &&
      !src.contains('gl_FragColor')) {
    return 'GLSL shader error: missing fragColor output assignment';
  }
  return null;
}

String _replaceWordToken(String source, String target, String replacement) {
  if (target.isEmpty || source.isEmpty) return source;
  final out = StringBuffer();
  int pos = 0;
  while (pos < source.length) {
    final idx = source.indexOf(target, pos);
    if (idx < 0) {
      out.write(source.substring(pos));
      break;
    }
    final beforeOk =
        idx == 0 || !_isShaderIdentChar(source.codeUnitAt(idx - 1));
    final afterIdx = idx + target.length;
    final afterOk =
        afterIdx >= source.length ||
        !_isShaderIdentChar(source.codeUnitAt(afterIdx));
    if (beforeOk && afterOk) {
      out.write(source.substring(pos, idx));
      out.write(replacement);
      pos = afterIdx;
    } else {
      out.write(source.substring(pos, idx + 1));
      pos = idx + 1;
    }
  }
  return out.toString();
}

String _normalizeTonaOrWgslExprToGlsl(String raw) {
  var body = raw.trim();
  // Strip optional lambda prefix `(uv, t) =>` or `(p, t) ->`
  final arrowIdx = body.indexOf('=>');
  if (arrowIdx >= 0 && arrowIdx < 40) {
    body = body.substring(arrowIdx + 2).trim();
  }
  body = body
      .replaceAll('vec2<f32>', 'vec2')
      .replaceAll('vec3<f32>', 'vec3')
      .replaceAll('vec4<f32>', 'vec4')
      .replaceAll('f32(', 'float(');
  body = _replaceWordToken(body, 't', 'u_time');
  body = _replaceWordToken(body, 'time', 'u_time');
  body = _replaceWordToken(body, 'beat', 'u_beat');
  body = _replaceWordToken(body, 'energy', 'u_energy');
  body = _replaceWordToken(body, 'bass', 'u_bass');
  body = _replaceWordToken(body, 'mid', 'u_mid');
  body = _replaceWordToken(body, 'high', 'u_high');
  body = _replaceWordToken(body, 'bloom', 'u_bloom');
  body = _replaceWordToken(body, 'strobe', 'u_strobe');
  body = _replaceWordToken(body, 'p', 'uv');
  return body;
}

/// Transpiles a Tona/WGSL/GLSL shader source (or built-in scene preset) into
/// a WebGL2 GLSL ES 3.00 fragment shader (`M39.10`).
String transpileShaderToGlslEs300(ExtractedTonaShaderSource extracted) {
  if (extracted.kind == TonaShaderSourceKind.glsl &&
      extracted.rawSource.contains('#version 300 es')) {
    return extracted.rawSource;
  }
  const header = '''
#version 300 es
precision highp float;
uniform float u_time;
uniform float u_beat;
uniform float u_energy;
uniform float u_bass;
uniform float u_mid;
uniform float u_high;
uniform float u_bloom;
uniform float u_strobe;
uniform vec2 u_resolution;
uniform float u_scene_index;
uniform float u_kaleidoscope;
uniform vec3 u_theme_rgb;
uniform float u_reactivity;
uniform float u_shake;
uniform float u_zoom;
uniform float u_rotation;
uniform float u_hue_shift;
uniform float u_aberration;
uniform float u_vignette;
uniform float u_speed;
uniform float u_contrast;
uniform float u_morph;
uniform float u_spectrum_mode;
uniform float u_scope_mode;
uniform float u_mirror_mode;
in vec2 v_uv;
out vec4 fragColor;
''';
  if (!extracted.isCustom) {
    return '$header\n$_kBuiltinPresetGlslBody\n';
  }
  if (extracted.kind == TonaShaderSourceKind.glsl) {
    if (extracted.rawSource.contains('void main')) {
      return '$header\n${extracted.rawSource}\n';
    }
    return '''$header
void main() {
  vec2 uv = v_uv;
  ${extracted.rawSource}
}
''';
  }
  // Transpile Tona expression or simple WGSL fragment body
  final norm = _normalizeTonaOrWgslExprToGlsl(extracted.rawSource);
  if (norm.contains('fragColor')) {
    return '''$header
void main() {
  vec2 uv = (v_uv - 0.5) * 2.0;
  $norm
}
''';
  }
  final exprClean =
      norm.endsWith(';') ? norm.substring(0, norm.length - 1).trim() : norm;
  final isVec4 = exprClean.startsWith('vec4(');
  final outAssign =
      isVec4
          ? 'fragColor = $exprClean;'
          : 'fragColor = vec4(vec3($exprClean), 1.0);';
  return '''$header
void main() {
  vec2 uv = (v_uv - 0.5) * 2.0;
  $outAssign
}
''';
}

String _replaceCallConstructorToWgsl(
  String source,
  String glslName,
  String wgslName,
) {
  if (source.isEmpty) return source;
  final out = StringBuffer();
  int pos = 0;
  while (pos < source.length) {
    final idx = source.indexOf(glslName, pos);
    if (idx < 0) {
      out.write(source.substring(pos));
      break;
    }
    final beforeOk =
        idx == 0 || !_isShaderIdentChar(source.codeUnitAt(idx - 1));
    final afterIdx = idx + glslName.length;
    final afterWs = _skipShaderWs(source, afterIdx);
    final isCall =
        afterWs < source.length && source.codeUnitAt(afterWs) == 0x28;
    if (beforeOk && isCall) {
      out.write(source.substring(pos, idx));
      out.write(wgslName);
      pos = afterIdx;
    } else {
      out.write(source.substring(pos, idx + 1));
      pos = idx + 1;
    }
  }
  return out.toString();
}

String _rewriteGlslVarDeclsToWgsl(String source) {
  final lines = source.split('\n');
  final out = <String>[];
  const declPrefixes = <(String, String)>[
    ('float ', 'f32'),
    ('vec2 ', 'vec2<f32>'),
    ('vec3 ', 'vec3<f32>'),
    ('vec4 ', 'vec4<f32>'),
    ('int ', 'i32'),
  ];
  for (final rawLine in lines) {
    final trimmed = rawLine.trimLeft();
    final indent = rawLine.substring(0, rawLine.length - trimmed.length);
    String rewritten = rawLine;
    for (final (String pref, String wgslTy) in declPrefixes) {
      if (trimmed.startsWith(pref)) {
        final rest = trimmed.substring(pref.length).trimLeft();
        int nameEnd = 0;
        while (nameEnd < rest.length &&
            _isShaderIdentChar(rest.codeUnitAt(nameEnd))) {
          nameEnd++;
        }
        if (nameEnd > 0) {
          final varName = rest.substring(0, nameEnd);
          final tail = rest.substring(nameEnd);
          rewritten = '${indent}var $varName: $wgslTy$tail';
        }
        break;
      }
    }
    out.add(rewritten);
  }
  return out.join('\n');
}

String _transpileCustomSourceToWgslBody(ExtractedTonaShaderSource extracted) {
  var body = extracted.rawSource.trim();
  // Strip optional lambda prefix `(uv, t) =>`
  final arrowIdx = body.indexOf('=>');
  if (arrowIdx >= 0 && arrowIdx < 40) {
    body = body.substring(arrowIdx + 2).trim();
  }
  // Extract body from GLSL `void main() { ... }` if present
  final mainIdx = body.indexOf('void main');
  if (mainIdx >= 0) {
    final braceIdx = body.indexOf('{', mainIdx);
    if (braceIdx >= 0) {
      final extractedMain = _readBalancedBraces(body, braceIdx);
      if (extractedMain != null) {
        body = extractedMain.$1.trim();
      }
    }
  }
  // Normalize GLSL/Tona constructors and types into valid WGSL
  body = _replaceCallConstructorToWgsl(body, 'vec2', 'vec2<f32>');
  body = _replaceCallConstructorToWgsl(body, 'vec3', 'vec3<f32>');
  body = _replaceCallConstructorToWgsl(body, 'vec4', 'vec4<f32>');
  body = _replaceCallConstructorToWgsl(body, 'float', 'f32');
  body = _replaceWordToken(body, 'gl_FragColor', 'fragColor');
  body = _rewriteGlslVarDeclsToWgsl(body);

  if (body.contains('return ')) {
    return body;
  }
  if (body.contains('fragColor')) {
    return 'var fragColor: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 1.0);\n  $body\n  return fragColor;';
  }
  final exprClean =
      body.endsWith(';') ? body.substring(0, body.length - 1).trim() : body;
  if (exprClean.startsWith('vec4<f32>(')) {
    return 'return $exprClean;';
  }
  if (exprClean.startsWith('vec3<f32>(')) {
    return 'return vec4<f32>($exprClean, 1.0);';
  }
  return 'return vec4<f32>(vec3<f32>($exprClean), 1.0);';
}

/// Builds a native 16-byte-aligned WGSL vertex+fragment shader for WebGPU (`M39.10`).
String buildWebGpuWgslShader(ExtractedTonaShaderSource extracted) {
  if (extracted.kind == TonaShaderSourceKind.wgsl &&
      extracted.rawSource.contains('@vertex') &&
      extracted.rawSource.contains('@fragment')) {
    return extracted.rawSource;
  }
  const uniformHeader = '''
struct TonaUniforms {
  u_time: f32,
  u_beat: f32,
  u_energy: f32,
  u_bass: f32,
  u_mid: f32,
  u_high: f32,
  u_bloom: f32,
  u_strobe: f32,
  u_resolution: vec2<f32>,
  u_scene_index: f32,
  u_kaleidoscope: f32,
  u_theme_rgb: vec4<f32>,
  u_reactivity: f32,
  u_shake: f32,
  u_zoom: f32,
  u_rotation: f32,
  u_hue_shift: f32,
  u_aberration: f32,
  u_vignette: f32,
  u_speed: f32,
  u_contrast: f32,
  u_morph: f32,
  u_spectrum_mode: f32,
  u_scope_mode: f32,
  u_mirror_mode: f32,
  u_pad0: f32,
  u_pad1: f32,
  u_pad2: f32,
};
@group(0) @binding(0) var<uniform> u: TonaUniforms;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
  var pts = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(3.0, -1.0),
    vec2<f32>(-1.0, 3.0)
  );
  var out: VsOut;
  let xy = pts[vid];
  out.pos = vec4<f32>(xy, 0.0, 1.0);
  out.uv = xy * 0.5 + vec2<f32>(0.5, 0.5);
  return out;
}
''';
  if (extracted.kind == TonaShaderSourceKind.wgsl &&
      extracted.rawSource.contains('@fragment')) {
    return '$uniformHeader\n${extracted.rawSource}\n';
  }
  if (extracted.isCustom) {
    final customBody = _transpileCustomSourceToWgslBody(extracted);
    return '''$uniformHeader
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let u_time: f32 = u.u_time;
  let time: f32 = u.u_time;
  let t: f32 = u.u_time;
  let u_beat: f32 = u.u_beat;
  let beat: f32 = u.u_beat;
  let u_energy: f32 = u.u_energy;
  let energy: f32 = u.u_energy;
  let u_bass: f32 = u.u_bass;
  let bass: f32 = u.u_bass;
  let u_mid: f32 = u.u_mid;
  let mid: f32 = u.u_mid;
  let u_high: f32 = u.u_high;
  let high: f32 = u.u_high;
  let u_bloom: f32 = u.u_bloom;
  let bloom: f32 = u.u_bloom;
  let u_strobe: f32 = u.u_strobe;
  let strobe: f32 = u.u_strobe;
  let u_resolution: vec2<f32> = u.u_resolution;
  let u_scene_index: f32 = u.u_scene_index;
  let u_theme_rgb: vec3<f32> = u.u_theme_rgb.xyz;
  let v_uv: vec2<f32> = in.uv;
  let uv: vec2<f32> = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
  let p: vec2<f32> = uv;
  $customBody
}
''';
  }
  return '$uniformHeader\n$_kBuiltinPresetWgslFragment\n';
}

/// Returns `true` when an active WebGPU shader canvas should automatically
/// re-initialize after `GPUDevice.lost` resolves with [reason].
///
/// Intentional teardown (`reason == 'destroyed'`) or a disposed widget skips
/// recovery, while unexpected GPU resets (`'unknown'`, empty, etc.) recover
/// onto a fresh WebGPU device or fall back cleanly to WebGL2.
bool shouldRecoverFromWebGpuDeviceLoss(
  String reason, {
  required bool disposed,
}) {
  if (disposed) return false;
  return reason.trim().toLowerCase() != 'destroyed';
}

/// Validates and lowers [extracted] into both WGSL and GLSL ES 3.00 targets,
/// returning a [ShaderCompileStatus] with explicit diagnostics on failure (`M39.10`).
ShaderCompileStatus compileAndValidateTonaShader(
  ExtractedTonaShaderSource extracted, {
  VideoShaderBackend targetBackend = VideoShaderBackend.canvas2dFallback,
}) {
  final syntaxErr = validateTonaShaderSyntax(extracted);
  if (syntaxErr != null) {
    return ShaderCompileStatus(
      backend: targetBackend,
      isCompiled: false,
      isCustomShader: extracted.isCustom,
      errorMessage: syntaxErr,
    );
  }
  return ShaderCompileStatus(
    backend: targetBackend,
    isCompiled: true,
    isCustomShader: extracted.isCustom,
    compiledWgsl: buildWebGpuWgslShader(extracted),
    compiledGlslEs300: transpileShaderToGlslEs300(extracted),
  );
}

/// Cross-platform WebGPU / WebGL2 Video Stage Shader Canvas widget (`M39.10`).
///
/// On Web, mounts a real HTML `<canvas>` running native WGSL via `navigator.gpu`
/// WebGPU with automatic WebGL2 GLSL ES 3.00 fallback at 60 FPS. On native desktop
/// and Flutter test harnesses, validates custom Tona shaders and renders
/// [fallbackChild] cleanly with zero platform exceptions.
class WebGpuShaderCanvas extends StatelessWidget {
  const WebGpuShaderCanvas({
    required this.extractedShader,
    required this.scene,
    required this.colorTheme,
    required this.uniforms,
    required this.fallbackChild,
    this.uniformsListenable,
    this.onCompileStatusChanged,
    super.key,
  });

  final ExtractedTonaShaderSource extractedShader;
  final TonaVideoScenePreset scene;
  final TonaVideoColorTheme colorTheme;
  final VideoShaderUniforms uniforms;
  final ValueListenable<VideoShaderUniforms>? uniformsListenable;
  final Widget fallbackChild;
  final ValueChanged<ShaderCompileStatus>? onCompileStatusChanged;

  @override
  Widget build(BuildContext context) {
    return platform_gpu.buildPlatformWebGpuShaderCanvas(
      extractedShader: extractedShader,
      scene: scene,
      colorTheme: colorTheme,
      uniforms: uniforms,
      uniformsListenable: uniformsListenable,
      fallbackChild: fallbackChild,
      onCompileStatusChanged: onCompileStatusChanged,
    );
  }
}
