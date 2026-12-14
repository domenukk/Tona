import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';
import 'dart:ui_web' as ui_web;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/material.dart';

import '../visualizers_and_collab/visualizers_and_collab_panel.dart'
    show TonaVideoColorTheme, TonaVideoScenePreset;
import 'web_gpu_shader_canvas.dart';

@JS('document.createElement')
external JSObject _domCreateElement(JSString tagName);

@JS('window.requestAnimationFrame')
external int _requestAnimationFrame(JSFunction callback);

@JS('window.cancelAnimationFrame')
external void _cancelAnimationFrame(int handle);

@JS('navigator')
external JSObject _navigatorObj;

int _nextShaderCanvasViewId = 0;

/// WebGPU / WebGL2 live shader canvas implementation using pure `dart:js_interop` (`M39.10`).
Widget buildPlatformWebGpuShaderCanvas({
  required ExtractedTonaShaderSource extractedShader,
  required TonaVideoScenePreset scene,
  required TonaVideoColorTheme colorTheme,
  required VideoShaderUniforms uniforms,
  required Widget fallbackChild,
  ValueListenable<VideoShaderUniforms>? uniformsListenable,
  ValueChanged<ShaderCompileStatus>? onCompileStatusChanged,
}) {
  return _WebGpuShaderCanvasWidget(
    extractedShader: extractedShader,
    uniforms: uniforms,
    uniformsListenable: uniformsListenable,
    fallbackChild: fallbackChild,
    onCompileStatusChanged: onCompileStatusChanged,
  );
}

class _WebGpuShaderCanvasWidget extends StatefulWidget {
  const _WebGpuShaderCanvasWidget({
    required this.extractedShader,
    required this.uniforms,
    required this.fallbackChild,
    this.uniformsListenable,
    this.onCompileStatusChanged,
  });

  final ExtractedTonaShaderSource extractedShader;
  final VideoShaderUniforms uniforms;
  final ValueListenable<VideoShaderUniforms>? uniformsListenable;
  final Widget fallbackChild;
  final ValueChanged<ShaderCompileStatus>? onCompileStatusChanged;

  @override
  State<_WebGpuShaderCanvasWidget> createState() =>
      _WebGpuShaderCanvasWidgetState();
}

class _WebGpuShaderCanvasWidgetState extends State<_WebGpuShaderCanvasWidget> {
  late final String _viewType;
  JSObject? _canvas;
  VideoShaderBackend _activeBackend = VideoShaderBackend.canvas2dFallback;
  bool _useGpuSurface = false;
  int? _rafId;
  JSFunction? _rafCallback;
  bool _disposed = false;

  // WebGPU handles
  JSObject? _gpuDevice;
  JSObject? _gpuContext;
  JSObject? _gpuPipeline;
  JSObject? _gpuUniformBuffer;
  JSObject? _gpuBindGroup;
  bool _webGpuRecoveryInFlight = false;
  int _webGpuConsecutiveRecoveryAttempts = 0;

  static const int _kMaxWebGpuRecoveryAttempts = 2;

  // WebGL2 handles & link-time cached uniform locations (`M40.8f`)
  JSObject? _gl;
  JSObject? _glProgram;
  final Map<String, JSAny?> _glUniformLocs = <String, JSAny?>{};
  JSNumber? _glTrianglesMode;

  static const int _kWgslUniformBufferBytes = 128;
  static const int _kWgslUniformFloatCount = 32;
  static const double _kPausedTimeEpsilon = 0.001;
  static const double _kPausedPreviewPhaseSec = 2.4;

  static const List<String> _kGlUniformNames = <String>[
    'u_time',
    'u_beat',
    'u_energy',
    'u_bass',
    'u_mid',
    'u_high',
    'u_bloom',
    'u_strobe',
    'u_scene_index',
    'u_kaleidoscope',
    'u_reactivity',
    'u_shake',
    'u_zoom',
    'u_rotation',
    'u_hue_shift',
    'u_aberration',
    'u_vignette',
    'u_speed',
    'u_contrast',
    'u_morph',
    'u_spectrum_mode',
    'u_scope_mode',
    'u_mirror_mode',
    'u_resolution',
    'u_theme_rgb',
  ];

  void _onUniformsListenableChanged() {
    if (_useGpuSurface && !_disposed) {
      _scheduleSingleFrame();
    }
  }

  @override
  void initState() {
    super.initState();
    widget.uniformsListenable?.addListener(_onUniformsListenableChanged);
    _viewType = 'tona-video-gpu-canvas-${_nextShaderCanvasViewId++}';
    final canvas = _domCreateElement('canvas'.toJS);
    canvas.setProperty('width'.toJS, 640.toJS);
    canvas.setProperty('height'.toJS, 360.toJS);
    final styleObj = canvas.getProperty<JSObject>('style'.toJS);
    styleObj.setProperty('width'.toJS, '100%'.toJS);
    styleObj.setProperty('height'.toJS, '100%'.toJS);
    styleObj.setProperty('display'.toJS, 'block'.toJS);
    _canvas = canvas;

    ui_web.platformViewRegistry.registerViewFactory(
      _viewType,
      (int _) => canvas,
    );
    unawaited(_initOrRecompileGpuPipeline());
  }

  @override
  void didUpdateWidget(covariant _WebGpuShaderCanvasWidget oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.uniformsListenable != widget.uniformsListenable) {
      oldWidget.uniformsListenable?.removeListener(
        _onUniformsListenableChanged,
      );
      widget.uniformsListenable?.addListener(_onUniformsListenableChanged);
    }
    if (oldWidget.extractedShader != widget.extractedShader) {
      _webGpuConsecutiveRecoveryAttempts = 0;
      unawaited(_initOrRecompileGpuPipeline());
    } else if (_useGpuSurface &&
        (oldWidget.uniforms != widget.uniforms ||
            oldWidget.uniformsListenable != widget.uniformsListenable)) {
      _scheduleSingleFrame();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    widget.uniformsListenable?.removeListener(_onUniformsListenableChanged);
    final raf = _rafId;
    if (raf != null) {
      _cancelAnimationFrame(raf);
      _rafId = null;
    }
    _disposeGlProgram();
    _releaseGlContext();
    _teardownWebGpuResources(destroyDevice: true);
    _canvas = null;
    super.dispose();
  }

  void _teardownWebGpuResources({required bool destroyDevice}) {
    _destroyGpuUniformBuffer();
    final gpuCtx = _gpuContext;
    if (gpuCtx != null) {
      try {
        gpuCtx.callMethod<JSAny?>('unconfigure'.toJS);
      } on Object catch (err) {
        debugPrint('[WebGpuShaderCanvas] WebGPU unconfigure note: $err');
      }
      _gpuContext = null;
    }
    final gpuDev = _gpuDevice;
    _gpuDevice = null;
    if (destroyDevice && gpuDev != null) {
      try {
        gpuDev.callMethod<JSAny?>('destroy'.toJS);
      } on Object catch (err) {
        debugPrint('[WebGpuShaderCanvas] WebGPU device destroy note: $err');
      }
    }
    _gpuPipeline = null;
    _gpuBindGroup = null;
  }

  void _attachWebGpuDeviceLostListener(JSObject device) {
    try {
      final lostPromise = device.getProperty<JSPromise<JSObject>?>('lost'.toJS);
      if (lostPromise == null || lostPromise.isUndefinedOrNull) return;
      unawaited(_handleWebGpuDeviceLost(device, lostPromise));
    } on Object catch (err) {
      debugPrint(
        '[WebGpuShaderCanvas] WebGPU device.lost attach warning: $err',
      );
    }
  }

  Future<void> _handleWebGpuDeviceLost(
    JSObject device,
    JSPromise<JSObject> lostPromise,
  ) async {
    try {
      final lostInfo = await lostPromise.toDart;
      if (_disposed || !identical(_gpuDevice, device)) {
        return;
      }
      final reasonAny = lostInfo.getProperty<JSAny?>('reason'.toJS);
      final messageAny = lostInfo.getProperty<JSAny?>('message'.toJS);
      final reason =
          (reasonAny != null && reasonAny.isA<JSString>())
              ? (reasonAny as JSString).toDart
              : 'unknown';
      final message =
          (messageAny != null && messageAny.isA<JSString>())
              ? (messageAny as JSString).toDart
              : '';
      debugPrint(
        '[WebGpuShaderCanvas] WebGPU device lost (reason=$reason): '
        '${message.isEmpty ? "no driver detail" : message}',
      );
      _teardownWebGpuResources(destroyDevice: false);
      if (!shouldRecoverFromWebGpuDeviceLoss(reason, disposed: _disposed)) {
        return;
      }
      if (_webGpuRecoveryInFlight) {
        return;
      }
      _webGpuRecoveryInFlight = true;
      try {
        _webGpuConsecutiveRecoveryAttempts += 1;
        if (_webGpuConsecutiveRecoveryAttempts <= _kMaxWebGpuRecoveryAttempts) {
          await _initOrRecompileGpuPipeline();
        } else {
          debugPrint(
            '[WebGpuShaderCanvas] WebGPU lost $_webGpuConsecutiveRecoveryAttempts '
            'consecutive times — transitioning to WebGL2 fallback.',
          );
          await _initOrRecompileGpuPipeline(skipWebGpu: true);
        }
      } finally {
        _webGpuRecoveryInFlight = false;
      }
    } on Object catch (err) {
      if (_disposed || !identical(_gpuDevice, device)) return;
      debugPrint(
        '[WebGpuShaderCanvas] WebGPU device.lost listener error: $err',
      );
    }
  }

  void _destroyGpuUniformBuffer() {
    final buf = _gpuUniformBuffer;
    if (buf != null) {
      try {
        buf.callMethod<JSAny?>('destroy'.toJS);
      } on Object catch (err) {
        debugPrint('[WebGpuShaderCanvas] WebGPU buffer destroy note: $err');
      }
      _gpuUniformBuffer = null;
    }
  }

  void _disposeGlProgram() {
    _glUniformLocs.clear();
    _glTrianglesMode = null;
    final gl = _gl;
    final prog = _glProgram;
    if (gl != null && prog != null) {
      try {
        gl.callMethod<JSAny?>('deleteProgram'.toJS, prog);
      } on Object catch (err) {
        debugPrint('[WebGpuShaderCanvas] WebGL2 deleteProgram warning: $err');
      }
      _glProgram = null;
    }
  }

  void _releaseGlContext() {
    final gl = _gl;
    if (gl != null) {
      try {
        final loseExt = gl.callMethod<JSAny?>(
          'getExtension'.toJS,
          'WEBGL_lose_context'.toJS,
        );
        if (loseExt != null && !loseExt.isUndefinedOrNull) {
          (loseExt as JSObject).callMethod<JSAny?>('loseContext'.toJS);
        }
      } on Object catch (err) {
        debugPrint('[WebGpuShaderCanvas] WebGL2 loseContext note: $err');
      }
      _gl = null;
    }
  }

  void _reportStatus(ShaderCompileStatus status) {
    if (_disposed || !mounted) return;
    setState(() {
      _activeBackend = status.backend;
      _useGpuSurface =
          status.isCompiled &&
          (status.backend == VideoShaderBackend.webGpu ||
              status.backend == VideoShaderBackend.webGl2);
    });
    widget.onCompileStatusChanged?.call(status);
  }

  Future<void> _initOrRecompileGpuPipeline({bool skipWebGpu = false}) async {
    final precheck = compileAndValidateTonaShader(
      widget.extractedShader,
      targetBackend: VideoShaderBackend.webGl2,
    );
    if (precheck.hasError) {
      _reportStatus(
        ShaderCompileStatus(
          backend: VideoShaderBackend.canvas2dFallback,
          isCompiled: false,
          isCustomShader: widget.extractedShader.isCustom,
          errorMessage: precheck.errorMessage,
        ),
      );
      return;
    }

    // 1. Prefer WebGPU (`navigator.gpu`) for native WGSL execution
    if (!skipWebGpu) {
      final webGpuOutcome = await _tryInitWebGpu(precheck.compiledWgsl);
      if (_disposed) return;
      if (webGpuOutcome.compiled) {
        _reportStatus(
          ShaderCompileStatus(
            backend: VideoShaderBackend.webGpu,
            isCompiled: true,
            isCustomShader: widget.extractedShader.isCustom,
            compiledWgsl: precheck.compiledWgsl,
            compiledGlslEs300: precheck.compiledGlslEs300,
          ),
        );
        _ensureAnimationLoop();
        return;
      }
      if (webGpuOutcome.compileError != null) {
        // Preserve real WebGPU WGSL compilation errors — do NOT overwrite via WebGL2 fallback!
        _reportStatus(
          ShaderCompileStatus(
            backend: VideoShaderBackend.canvas2dFallback,
            isCompiled: false,
            isCustomShader: widget.extractedShader.isCustom,
            errorMessage: webGpuOutcome.compileError,
            compiledWgsl: precheck.compiledWgsl,
            compiledGlslEs300: precheck.compiledGlslEs300,
          ),
        );
        return;
      }
    }

    // 2. Graceful fallback to WebGL2 GLSL ES 3.00 ONLY when WebGPU hardware/API is unavailable
    final glErr = _tryInitWebGl2(precheck.compiledGlslEs300);
    if (_disposed) return;
    if (glErr == null && _glProgram != null) {
      _reportStatus(
        ShaderCompileStatus(
          backend: VideoShaderBackend.webGl2,
          isCompiled: true,
          isCustomShader: widget.extractedShader.isCustom,
          compiledWgsl: precheck.compiledWgsl,
          compiledGlslEs300: precheck.compiledGlslEs300,
        ),
      );
      _ensureAnimationLoop();
      return;
    }

    _reportStatus(
      ShaderCompileStatus(
        backend: VideoShaderBackend.canvas2dFallback,
        isCompiled: glErr == null,
        isCustomShader: widget.extractedShader.isCustom,
        errorMessage: glErr,
        compiledWgsl: precheck.compiledWgsl,
        compiledGlslEs300: precheck.compiledGlslEs300,
      ),
    );
  }

  Future<({bool compiled, String? compileError})> _tryInitWebGpu(
    String wgslSource,
  ) async {
    try {
      final canvas = _canvas;
      if (canvas == null) return (compiled: false, compileError: null);
      final gpuAny = _navigatorObj.getProperty<JSAny?>('gpu'.toJS);
      if (gpuAny == null || gpuAny.isUndefinedOrNull) {
        return (compiled: false, compileError: null);
      }
      final gpu = gpuAny as JSObject;
      if (_gpuDevice == null) {
        final adapterPromise = gpu.callMethod<JSPromise<JSAny?>>(
          'requestAdapter'.toJS,
        );
        final adapterAny = await adapterPromise.toDart;
        if (_disposed || adapterAny == null || adapterAny.isUndefinedOrNull) {
          return (compiled: false, compileError: null);
        }
        final adapter = adapterAny as JSObject;
        final devPromise = adapter.callMethod<JSPromise<JSAny?>>(
          'requestDevice'.toJS,
        );
        final devAny = await devPromise.toDart;
        if (devAny == null || devAny.isUndefinedOrNull) {
          return (compiled: false, compileError: null);
        }
        final newDevice = devAny as JSObject;
        if (_disposed) {
          try {
            newDevice.callMethod<JSAny?>('destroy'.toJS);
          } on Object catch (err) {
            debugPrint(
              '[WebGpuShaderCanvas] WebGPU post-dispose device destroy note: $err',
            );
          }
          return (compiled: false, compileError: null);
        }
        _gpuDevice = newDevice;
        _attachWebGpuDeviceLostListener(newDevice);
      }
      final device = _gpuDevice!;
      final ctxAny = canvas.callMethod<JSAny?>(
        'getContext'.toJS,
        'webgpu'.toJS,
      );
      if (ctxAny == null || ctxAny.isUndefinedOrNull) {
        return (compiled: false, compileError: null);
      }
      final ctx = ctxAny as JSObject;
      final format = gpu.callMethod<JSString>('getPreferredCanvasFormat'.toJS);
      final cfg = JSObject();
      cfg.setProperty('device'.toJS, device);
      cfg.setProperty('format'.toJS, format);
      cfg.setProperty('alphaMode'.toJS, 'opaque'.toJS);
      ctx.callMethod<JSAny?>('configure'.toJS, cfg);
      _gpuContext = ctx;

      final modDesc = JSObject();
      modDesc.setProperty('code'.toJS, wgslSource.toJS);
      final shaderModule = device.callMethod<JSObject>(
        'createShaderModule'.toJS,
        modDesc,
      );
      final infoPromise = shaderModule.callMethod<JSPromise<JSObject>>(
        'getCompilationInfo'.toJS,
      );
      final compInfo = await infoPromise.toDart;
      final messages = compInfo.getProperty<JSObject>('messages'.toJS);
      final msgLen = (messages.getProperty<JSNumber>('length'.toJS)).toDartInt;
      for (int i = 0; i < msgLen; i++) {
        final m = messages.getProperty<JSObject>(i.toJS);
        final typeStr = (m.getProperty<JSString>('type'.toJS)).toDart;
        if (typeStr == 'error') {
          final text = (m.getProperty<JSString>('message'.toJS)).toDart;
          return (compiled: false, compileError: 'WebGPU WGSL error: $text');
        }
      }

      final bufDesc = JSObject();
      bufDesc.setProperty('size'.toJS, _kWgslUniformBufferBytes.toJS);
      // GPUBufferUsage.UNIFORM (0x40) | GPUBufferUsage.COPY_DST (0x08) = 0x48
      bufDesc.setProperty('usage'.toJS, 0x48.toJS);
      final uniformBuffer = device.callMethod<JSObject>(
        'createBuffer'.toJS,
        bufDesc,
      );

      final vertStage = JSObject();
      vertStage.setProperty('module'.toJS, shaderModule);
      vertStage.setProperty('entryPoint'.toJS, 'vs_main'.toJS);

      final target0 = JSObject();
      target0.setProperty('format'.toJS, format);
      final targets = JSArray<JSObject>.withLength(1);
      targets[0] = target0;

      final fragStage = JSObject();
      fragStage.setProperty('module'.toJS, shaderModule);
      fragStage.setProperty('entryPoint'.toJS, 'fs_main'.toJS);
      fragStage.setProperty('targets'.toJS, targets);

      final prim = JSObject();
      prim.setProperty('topology'.toJS, 'triangle-list'.toJS);

      final pipeDesc = JSObject();
      pipeDesc.setProperty('layout'.toJS, 'auto'.toJS);
      pipeDesc.setProperty('vertex'.toJS, vertStage);
      pipeDesc.setProperty('fragment'.toJS, fragStage);
      pipeDesc.setProperty('primitive'.toJS, prim);
      final pipeline = device.callMethod<JSObject>(
        'createRenderPipeline'.toJS,
        pipeDesc,
      );

      final layout0 = pipeline.callMethod<JSObject>(
        'getBindGroupLayout'.toJS,
        0.toJS,
      );
      final resObj = JSObject();
      resObj.setProperty('buffer'.toJS, uniformBuffer);
      final entry0 = JSObject();
      entry0.setProperty('binding'.toJS, 0.toJS);
      entry0.setProperty('resource'.toJS, resObj);
      final entries = JSArray<JSObject>.withLength(1);
      entries[0] = entry0;
      final bgDesc = JSObject();
      bgDesc.setProperty('layout'.toJS, layout0);
      bgDesc.setProperty('entries'.toJS, entries);
      final bindGroup = device.callMethod<JSObject>(
        'createBindGroup'.toJS,
        bgDesc,
      );

      _destroyGpuUniformBuffer();
      _gpuUniformBuffer = uniformBuffer;
      _gpuPipeline = pipeline;
      _gpuBindGroup = bindGroup;
      return (compiled: true, compileError: null);
    } on Object catch (err) {
      if (widget.extractedShader.isCustom &&
          _gpuDevice != null &&
          _gpuContext != null) {
        return (compiled: false, compileError: 'WebGPU WGSL error: $err');
      }
      debugPrint('[WebGpuShaderCanvas] WebGPU init fallback to WebGL2: $err');
      return (compiled: false, compileError: null);
    }
  }

  String? _tryInitWebGl2(String fragGlsl) {
    try {
      final canvas = _canvas;
      if (canvas == null) return null;
      final glAny =
          _gl ?? canvas.callMethod<JSAny?>('getContext'.toJS, 'webgl2'.toJS);
      if (glAny == null || glAny.isUndefinedOrNull) return null;
      final gl = glAny as JSObject;
      _gl = gl;
      _disposeGlProgram();

      const vertGlsl = '''#version 300 es
precision highp float;
out vec2 v_uv;
void main() {
  vec2 pos = vec2(
    (gl_VertexID == 1) ? 3.0 : -1.0,
    (gl_VertexID == 2) ? 3.0 : -1.0
  );
  v_uv = pos * 0.5 + 0.5;
  gl_Position = vec4(pos, 0.0, 1.0);
}
''';
      final vsType = gl.getProperty<JSNumber>('VERTEX_SHADER'.toJS);
      final fsType = gl.getProperty<JSNumber>('FRAGMENT_SHADER'.toJS);
      final compileStatusKey = gl.getProperty<JSNumber>('COMPILE_STATUS'.toJS);
      final linkStatusKey = gl.getProperty<JSNumber>('LINK_STATUS'.toJS);

      final vs = gl.callMethod<JSObject>('createShader'.toJS, vsType);
      gl.callMethod<JSAny?>('shaderSource'.toJS, vs, vertGlsl.toJS);
      gl.callMethod<JSAny?>('compileShader'.toJS, vs);

      final fs = gl.callMethod<JSObject>('createShader'.toJS, fsType);
      gl.callMethod<JSAny?>('shaderSource'.toJS, fs, fragGlsl.toJS);
      gl.callMethod<JSAny?>('compileShader'.toJS, fs);
      final fsOk =
          (gl.callMethod<JSBoolean>(
            'getShaderParameter'.toJS,
            fs,
            compileStatusKey,
          )).toDart;
      if (!fsOk) {
        final log =
            (gl.callMethod<JSString?>('getShaderInfoLog'.toJS, fs))?.toDart ??
            'Unknown WebGL2 fragment shader compile error';
        gl.callMethod<JSAny?>('deleteShader'.toJS, vs);
        gl.callMethod<JSAny?>('deleteShader'.toJS, fs);
        return 'WebGL2 compile error: ${log.trim()}';
      }

      final prog = gl.callMethod<JSObject>('createProgram'.toJS);
      gl.callMethod<JSAny?>('attachShader'.toJS, prog, vs);
      gl.callMethod<JSAny?>('attachShader'.toJS, prog, fs);
      gl.callMethod<JSAny?>('linkProgram'.toJS, prog);
      final linkOk =
          (gl.callMethod<JSBoolean>(
            'getProgramParameter'.toJS,
            prog,
            linkStatusKey,
          )).toDart;
      gl.callMethod<JSAny?>('deleteShader'.toJS, vs);
      gl.callMethod<JSAny?>('deleteShader'.toJS, fs);
      if (!linkOk) {
        final log =
            (gl.callMethod<JSString?>(
              'getProgramInfoLog'.toJS,
              prog,
            ))?.toDart ??
            'WebGL2 link failed';
        gl.callMethod<JSAny?>('deleteProgram'.toJS, prog);
        return 'WebGL2 link error: ${log.trim()}';
      }
      _glProgram = prog;
      for (final name in _kGlUniformNames) {
        final loc = gl.callMethod<JSAny?>(
          'getUniformLocation'.toJS,
          prog,
          name.toJS,
        );
        if (loc != null && !loc.isUndefinedOrNull) {
          _glUniformLocs[name] = loc;
        }
      }
      _glTrianglesMode = gl.getProperty<JSNumber>('TRIANGLES'.toJS);
      return null;
    } on Object catch (err) {
      return 'WebGL2 error: $err';
    }
  }

  /// Schedules a single coalesced GPU frame instead of spinning an unbounded 60 Hz idle rAF loop.
  void _scheduleSingleFrame() {
    if (_rafId != null || _disposed) return;
    _rafCallback ??=
        ((JSNumber _) {
          _rafId = null;
          if (_disposed || !mounted) return;
          _renderFrame();
        }).toJS;
    _rafId = _requestAnimationFrame(_rafCallback!);
  }

  void _ensureAnimationLoop() => _scheduleSingleFrame();

  void _renderFrame() {
    final u = widget.uniformsListenable?.value ?? widget.uniforms;
    final canvas = _canvas;
    if (canvas == null) return;
    final w = (canvas.getProperty<JSNumber>('width'.toJS)).toDartDouble;
    final h = (canvas.getProperty<JSNumber>('height'.toJS)).toDartDouble;
    final effectiveTime =
        u.timeSec > _kPausedTimeEpsilon ? u.timeSec : _kPausedPreviewPhaseSec;

    if (_activeBackend == VideoShaderBackend.webGpu &&
        _gpuDevice != null &&
        _gpuContext != null &&
        _gpuPipeline != null &&
        _gpuUniformBuffer != null &&
        _gpuBindGroup != null) {
      try {
        final floats = Float32List(_kWgslUniformFloatCount);
        floats[0] = effectiveTime;
        floats[1] = u.beat;
        floats[2] = u.energy;
        floats[3] = u.bass;
        floats[4] = u.mid;
        floats[5] = u.high;
        floats[6] = u.bloom;
        floats[7] = u.strobe;
        floats[8] = w > 0 ? w : 640.0;
        floats[9] = h > 0 ? h : 360.0;
        floats[10] = u.sceneIndex.toDouble();
        floats[11] = u.kaleidoscope;
        floats[12] = u.themeColor.r;
        floats[13] = u.themeColor.g;
        floats[14] = u.themeColor.b;
        floats[15] = 1.0;
        floats[16] = u.reactivity;
        floats[17] = u.cameraShake;
        floats[18] = u.zoom;
        floats[19] = u.rotation;
        floats[20] = u.hueShift;
        floats[21] = u.aberration;
        floats[22] = u.vignette;
        floats[23] = u.speed;
        floats[24] = u.contrast;
        floats[25] = u.morph;
        floats[26] = u.spectrumModeIndex.toDouble();
        floats[27] = u.scopeModeIndex.toDouble();
        floats[28] = u.mirrorModeIndex.toDouble();
        floats[29] = 0.0;
        floats[30] = 0.0;
        floats[31] = 0.0;

        final device = _gpuDevice!;
        final queue = device.getProperty<JSObject>('queue'.toJS);
        queue.callMethod<JSAny?>(
          'writeBuffer'.toJS,
          _gpuUniformBuffer!,
          0.toJS,
          floats.toJS,
        );
        final texture = _gpuContext!.callMethod<JSObject>(
          'getCurrentTexture'.toJS,
        );
        final view = texture.callMethod<JSObject>('createView'.toJS);
        final attach = JSObject();
        attach.setProperty('view'.toJS, view);
        attach.setProperty('loadOp'.toJS, 'clear'.toJS);
        attach.setProperty('storeOp'.toJS, 'store'.toJS);
        final attachments = JSArray<JSObject>.withLength(1);
        attachments[0] = attach;
        final passDesc = JSObject();
        passDesc.setProperty('colorAttachments'.toJS, attachments);

        final encoder = device.callMethod<JSObject>(
          'createCommandEncoder'.toJS,
        );
        final pass = encoder.callMethod<JSObject>(
          'beginRenderPass'.toJS,
          passDesc,
        );
        pass.callMethod<JSAny?>('setPipeline'.toJS, _gpuPipeline!);
        pass.callMethod<JSAny?>('setBindGroup'.toJS, 0.toJS, _gpuBindGroup!);
        pass.callMethod<JSAny?>('draw'.toJS, 3.toJS, 1.toJS, 0.toJS, 0.toJS);
        pass.callMethod<JSAny?>('end'.toJS);
        final cmdBuf = encoder.callMethod<JSObject>('finish'.toJS);
        final cmds = JSArray<JSObject>.withLength(1);
        cmds[0] = cmdBuf;
        queue.callMethod<JSAny?>('submit'.toJS, cmds);
        _webGpuConsecutiveRecoveryAttempts = 0;
      } on Object catch (err) {
        debugPrint('[WebGpuShaderCanvas] WebGPU render frame error: $err');
      }
      return;
    }

    if (_activeBackend == VideoShaderBackend.webGl2 &&
        _gl != null &&
        _glProgram != null) {
      try {
        final gl = _gl!;
        final prog = _glProgram!;
        gl.callMethod<JSAny?>(
          'viewport'.toJS,
          0.toJS,
          0.toJS,
          w.toInt().toJS,
          h.toInt().toJS,
        );
        gl.callMethod<JSAny?>('useProgram'.toJS, prog);
        void setFloat(String name, double val) {
          final loc = _glUniformLocs[name];
          if (loc != null) {
            gl.callMethod<JSAny?>('uniform1f'.toJS, loc, val.toJS);
          }
        }

        setFloat('u_time', effectiveTime);
        setFloat('u_beat', u.beat);
        setFloat('u_energy', u.energy);
        setFloat('u_bass', u.bass);
        setFloat('u_mid', u.mid);
        setFloat('u_high', u.high);
        setFloat('u_bloom', u.bloom);
        setFloat('u_strobe', u.strobe);
        setFloat('u_scene_index', u.sceneIndex.toDouble());
        setFloat('u_kaleidoscope', u.kaleidoscope);
        setFloat('u_reactivity', u.reactivity);
        setFloat('u_shake', u.cameraShake);
        setFloat('u_zoom', u.zoom);
        setFloat('u_rotation', u.rotation);
        setFloat('u_hue_shift', u.hueShift);
        setFloat('u_aberration', u.aberration);
        setFloat('u_vignette', u.vignette);
        setFloat('u_speed', u.speed);
        setFloat('u_contrast', u.contrast);
        setFloat('u_morph', u.morph);
        setFloat('u_spectrum_mode', u.spectrumModeIndex.toDouble());
        setFloat('u_scope_mode', u.scopeModeIndex.toDouble());
        setFloat('u_mirror_mode', u.mirrorModeIndex.toDouble());

        final resLoc = _glUniformLocs['u_resolution'];
        if (resLoc != null) {
          gl.callMethod<JSAny?>(
            'uniform2f'.toJS,
            resLoc,
            (w > 0 ? w : 640.0).toJS,
            (h > 0 ? h : 360.0).toJS,
          );
        }
        final rgbLoc = _glUniformLocs['u_theme_rgb'];
        if (rgbLoc != null) {
          gl.callMethod<JSAny?>(
            'uniform3f'.toJS,
            rgbLoc,
            u.themeColor.r.toJS,
            u.themeColor.g.toJS,
            u.themeColor.b.toJS,
          );
        }
        final triangles =
            _glTrianglesMode ?? gl.getProperty<JSNumber>('TRIANGLES'.toJS);
        gl.callMethod<JSAny?>('drawArrays'.toJS, triangles, 0.toJS, 3.toJS);
      } on Object catch (err) {
        debugPrint('[WebGpuShaderCanvas] WebGL2 render frame error: $err');
      }
    }
  }

  static const double _kMaxBackingDimPx = 1280.0;
  static const int _kMinBackingDimPx = 16;
  static const double _kMaxDevicePixelRatio = 2.0;
  int _lastBackingW = 640;
  int _lastBackingH = 360;

  void _syncCanvasBackingSize(
    double logicalW,
    double logicalH,
    double devicePixelRatio,
  ) {
    final canvas = _canvas;
    if (canvas == null ||
        !logicalW.isFinite ||
        !logicalH.isFinite ||
        logicalW < 2.0 ||
        logicalH < 2.0) {
      return;
    }
    final dpr =
        devicePixelRatio.isFinite
            ? devicePixelRatio.clamp(1.0, _kMaxDevicePixelRatio)
            : 1.0;
    final desiredW = logicalW * dpr;
    final desiredH = logicalH * dpr;
    final maxDim = desiredW > desiredH ? desiredW : desiredH;
    final scale = maxDim > _kMaxBackingDimPx ? _kMaxBackingDimPx / maxDim : 1.0;
    final maxInt = _kMaxBackingDimPx.toInt();
    final nextW = (desiredW * scale).round().clamp(_kMinBackingDimPx, maxInt);
    final nextH = (desiredH * scale).round().clamp(_kMinBackingDimPx, maxInt);
    if (nextW == _lastBackingW && nextH == _lastBackingH) return;
    _lastBackingW = nextW;
    _lastBackingH = nextH;
    canvas.setProperty('width'.toJS, nextW.toJS);
    canvas.setProperty('height'.toJS, nextH.toJS);
    _scheduleSingleFrame();
  }

  @override
  Widget build(BuildContext context) {
    if (!_useGpuSurface) {
      return widget.fallbackChild;
    }
    final dpr = MediaQuery.devicePixelRatioOf(context);
    return LayoutBuilder(
      builder: (BuildContext _, BoxConstraints constraints) {
        _syncCanvasBackingSize(
          constraints.maxWidth,
          constraints.maxHeight,
          dpr,
        );
        return HtmlElementView(viewType: _viewType);
      },
    );
  }
}
