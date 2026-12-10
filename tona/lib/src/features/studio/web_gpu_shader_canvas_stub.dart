import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/material.dart';

import '../visualizers_and_collab/visualizers_and_collab_panel.dart'
    show TonaVideoColorTheme, TonaVideoScenePreset;
import 'web_gpu_shader_canvas.dart';

/// Non-Web stub implementation of [WebGpuShaderCanvas] (`M39.10`).
///
/// Validates & transpiles custom Tona shaders so syntax errors are surfaced
/// honestly in headless/native environments, while rendering [fallbackChild].
Widget buildPlatformWebGpuShaderCanvas({
  required ExtractedTonaShaderSource extractedShader,
  required TonaVideoScenePreset scene,
  required TonaVideoColorTheme colorTheme,
  required VideoShaderUniforms uniforms,
  required Widget fallbackChild,
  ValueListenable<VideoShaderUniforms>? uniformsListenable,
  ValueChanged<ShaderCompileStatus>? onCompileStatusChanged,
}) {
  return _StubWebGpuShaderCanvas(
    extractedShader: extractedShader,
    fallbackChild: fallbackChild,
    onCompileStatusChanged: onCompileStatusChanged,
  );
}

class _StubWebGpuShaderCanvas extends StatefulWidget {
  const _StubWebGpuShaderCanvas({
    required this.extractedShader,
    required this.fallbackChild,
    this.onCompileStatusChanged,
  });

  final ExtractedTonaShaderSource extractedShader;
  final Widget fallbackChild;
  final ValueChanged<ShaderCompileStatus>? onCompileStatusChanged;

  @override
  State<_StubWebGpuShaderCanvas> createState() =>
      _StubWebGpuShaderCanvasState();
}

class _StubWebGpuShaderCanvasState extends State<_StubWebGpuShaderCanvas> {
  ShaderCompileStatus? _lastStatus;

  @override
  void initState() {
    super.initState();
    _validateAndReport();
  }

  @override
  void didUpdateWidget(covariant _StubWebGpuShaderCanvas oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.extractedShader != widget.extractedShader) {
      _validateAndReport();
    }
  }

  void _validateAndReport() {
    final next = compileAndValidateTonaShader(
      widget.extractedShader,
      targetBackend: VideoShaderBackend.canvas2dFallback,
    );
    if (next == _lastStatus) return;
    _lastStatus = next;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        widget.onCompileStatusChanged?.call(next);
      }
    });
  }

  @override
  Widget build(BuildContext context) => widget.fallbackChild;
}
