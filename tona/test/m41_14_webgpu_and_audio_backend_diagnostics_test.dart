import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/web_gpu_shader_canvas.dart';

import 'test_font_loader.dart';

final class _DiagnosticsProbeWebAudioDriver extends WebAudioDriver {
  _DiagnosticsProbeWebAudioDriver({
    required this.backendMode,
    required this.initialWebGpu,
    this.probedWebGpu,
    this.probeError,
  });

  final WebAudioBackendMode backendMode;
  final WebGpuComputeDiagnostics initialWebGpu;
  final WebGpuComputeDiagnostics? probedWebGpu;
  final Object? probeError;
  int probeCalls = 0;

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  WebAudioBackendMode getAudioBackendMode() => backendMode;

  @override
  WebGpuComputeDiagnostics getWebGpuComputeDiagnostics() => initialWebGpu;

  @override
  Future<WebGpuComputeDiagnostics> probeWebGpuCompute() async {
    probeCalls += 1;
    final err = probeError;
    if (err != null) {
      throw err;
    }
    return probedWebGpu ?? initialWebGpu;
  }
}

TonaStudioController _openControllerWithDriver(WebAudioDriver driver) {
  final dir = Directory.systemTemp.createTempSync('tona_m41_14_diag_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final ctrl = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: driver,
    initialIsPlaying: false,
    initialScript:
        'bpm: 124\nkick = Drum(#kick)\n#intro 2bars { kick [x _ x _] }\n',
  );
  addTearDown(ctrl.dispose);
  return ctrl;
}

void _setViewport(WidgetTester tester, Size size) {
  tester.view.devicePixelRatio = 1.0;
  tester.view.physicalSize = size;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => loadRealTestFonts());

  group('M41.14 — Typed WebGPU Compute & Audio Backend Diagnostics', () {
    test(
      '1. WebAudioBackendMode and WebGpuComputeDiagnostics parse canonical wire payloads with explicit unavailable reasons',
      () {
        expect(
          WebAudioBackendMode.fromWire('audio_worklet'),
          equals(WebAudioBackendMode.audioWorklet),
        );
        expect(
          WebAudioBackendMode.audioWorklet.displayLabel,
          equals('AudioWorklet'),
        );
        expect(
          WebAudioBackendMode.fromWire('scheduled_buffer_fallback'),
          equals(WebAudioBackendMode.scheduledBufferFallback),
        );
        expect(
          WebAudioBackendMode.scheduledBufferFallback.displayLabel,
          equals('Scheduled WebAudio'),
        );
        expect(
          WebAudioBackendMode.fromWire('native'),
          equals(WebAudioBackendMode.native),
        );
        expect(
          WebAudioBackendMode.fromWire('uninitialized'),
          equals(WebAudioBackendMode.uninitialized),
        );
        expect(
          WebAudioBackendMode.fromWire(null),
          equals(WebAudioBackendMode.uninitialized),
        );

        final activeGpu =
            WebGpuComputeDiagnostics.fromJson(const <String, Object?>{
              'supported': true,
              'available': true,
              'backend': 'webgpu',
              'adapterName': 'Apple M3 Max GPU',
              'architecture': 'metal-3',
              'maxStorageBufferBindingSize': 268435456,
              'maxComputeInvocationsPerWorkgroup': 1024,
              'reason': null,
            });
        expect(activeGpu.backend, equals(WebGpuComputeBackend.webgpu));
        expect(activeGpu.supported, isTrue);
        expect(activeGpu.available, isTrue);
        expect(activeGpu.adapterName, equals('Apple M3 Max GPU'));
        expect(activeGpu.architecture, equals('metal-3'));
        expect(activeGpu.maxStorageBufferBindingSize, equals(268435456));
        expect(activeGpu.maxComputeInvocationsPerWorkgroup, equals(1024));
        expect(activeGpu.reason, isNull);
        expect(
          activeGpu.statusSummary,
          equals('WebGPU · Apple M3 Max GPU (metal-3)'),
        );
        expect(
          activeGpu.detailSubtitle,
          equals('256 MB storage · 1024 invocations/workgroup'),
        );
        expect(
          WebGpuComputeDiagnostics.fromJson(activeGpu.toJson()),
          equals(activeGpu),
        );

        final httpFallback =
            WebGpuComputeDiagnostics.fromJson(const <String, Object?>{
              'supported': false,
              'available': false,
              'backend': 'webgl2_fallback',
              'adapterName': '',
              'architecture': '',
              'maxStorageBufferBindingSize': 0,
              'maxComputeInvocationsPerWorkgroup': 0,
              'reason': 'WebGPU requires a secure context (HTTPS or localhost)',
            });
        expect(
          httpFallback.backend,
          equals(WebGpuComputeBackend.webgl2Fallback),
        );
        expect(httpFallback.available, isFalse);
        expect(httpFallback.statusSummary, equals('WebGL2 Fallback'));
        expect(
          httpFallback.detailSubtitle,
          equals('WebGPU requires a secure context (HTTPS or localhost)'),
        );

        // Missing/blank unavailable reason must never be swallowed silently.
        final missingReason =
            WebGpuComputeDiagnostics.fromJson(const <String, Object?>{
              'supported': true,
              'available': false,
              'backend': 'unavailable',
              'reason': '   ',
            });
        expect(
          missingReason.reason,
          equals(WebGpuComputeDiagnostics.kDefaultUnavailableReason),
        );
        expect(
          missingReason.detailSubtitle,
          equals(WebGpuComputeDiagnostics.kDefaultUnavailableReason),
        );

        // Verify web_audio_driver_web.dart bridges cleanly without bare dynamic.
        final webDriverSrc =
            File(
              'lib/src/core/bridge/web_audio/web_audio_driver_web.dart',
            ).readAsStringSync();
        expect(webDriverSrc, contains('getAudioHealthStats'));
        expect(webDriverSrc, contains('audioBackendMode'));
        expect(webDriverSrc, contains('getWebGpuStatus'));
        expect(webDriverSrc, contains('probeWebGpuCompute'));
        expect(webDriverSrc, isNot(contains(' dynamic')));
      },
    );

    testWidgets(
      '2. PreferencesModal Audio and Video tabs render borderless diagnostics with zero overflow at desktop (1440x900) and mobile (390x844)',
      (WidgetTester tester) async {
        final List<FlutterErrorDetails> layoutErrors = <FlutterErrorDetails>[];
        final prevOnError = FlutterError.onError;
        FlutterError.onError = (FlutterErrorDetails details) {
          layoutErrors.add(details);
        };
        try {
          for (final Size viewport in const <Size>[
            Size(1440.0, 900.0),
            Size(390.0, 844.0),
          ]) {
            _setViewport(tester, viewport);

            // A. AudioWorklet + Active WebGPU adapter probed asynchronously
            final workletDriver = _DiagnosticsProbeWebAudioDriver(
              backendMode: WebAudioBackendMode.audioWorklet,
              initialWebGpu: WebGpuComputeDiagnostics.unprobed,
              probedWebGpu: const WebGpuComputeDiagnostics(
                backend: WebGpuComputeBackend.webgpu,
                supported: true,
                available: true,
                adapterName: 'Apple M3 Max GPU',
                architecture: 'metal-3',
                maxStorageBufferBindingSize: 268435456,
                maxComputeInvocationsPerWorkgroup: 1024,
              ),
            );
            final workletCtrl = _openControllerWithDriver(workletDriver);

            await tester.pumpWidget(
              MaterialApp(
                home: Scaffold(
                  body: StudioThemeScope(
                    theme: StudioThemeData.nordicObsidian,
                    themeManager: workletCtrl.themeManager,
                    child: PreferencesModal(
                      key: ValueKey<String>(
                        'pref_audio_worklet_${viewport.width}',
                      ),
                      initialPreferences: workletCtrl.preferences,
                      onSavePreferences: (_) {},
                      controller: workletCtrl,
                      initialTabName: 'audio',
                      isWebOverride: true,
                    ),
                  ),
                ),
              ),
            );
            await tester.pump();
            expect(
              find.byKey(const Key('pref_audio_backend_status_row')),
              findsOneWidget,
            );
            final workletRowRect = tester.getRect(
              find.byKey(const Key('pref_audio_backend_status_row')),
            );
            final workletLabelFinder = find.byKey(
              const Key('pref_audio_backend_mode_label'),
            );
            final workletLabelRect = tester.getRect(workletLabelFinder);
            expect(
              tester.widget<Text>(workletLabelFinder).data,
              equals('AudioWorklet'),
            );
            expect(
              tester.widget<Text>(workletLabelFinder).textAlign,
              equals(TextAlign.right),
            );
            expect(
              (workletRowRect.right - 8.0 - workletLabelRect.right).abs(),
              lessThanOrEqualTo(2.0),
              reason:
                  'AudioWorklet label must align flush-right within 2px of row content edge at $viewport '
                  '(labelRight=${workletLabelRect.right}, expected=${workletRowRect.right - 8.0})',
            );

            // Switch to Video tab -> triggers probeWebGpuCompute() and renders adapter info borderlessly
            await tester.pumpWidget(
              MaterialApp(
                home: Scaffold(
                  body: StudioThemeScope(
                    theme: StudioThemeData.nordicObsidian,
                    themeManager: workletCtrl.themeManager,
                    child: PreferencesModal(
                      key: ValueKey<String>(
                        'pref_video_webgpu_${viewport.width}',
                      ),
                      initialPreferences: workletCtrl.preferences,
                      onSavePreferences: (_) {},
                      controller: workletCtrl,
                      initialTabName: 'video',
                      isWebOverride: true,
                    ),
                  ),
                ),
              ),
            );
            await tester.pump();
            await tester.pump();
            expect(workletDriver.probeCalls, equals(1));
            expect(
              find.byKey(const Key('pref_video_webgpu_status_row')),
              findsOneWidget,
            );
            expect(
              tester
                  .widget<Text>(
                    find.byKey(const Key('pref_video_webgpu_status_label')),
                  )
                  .data,
              equals('WebGPU · Apple M3 Max GPU (metal-3)'),
            );
            expect(
              tester
                  .widget<Text>(
                    find.byKey(const Key('pref_video_webgpu_status_detail')),
                  )
                  .data,
              equals('256 MB storage · 1024 invocations/workgroup'),
            );

            // B. Scheduled WebAudio fallback + explicit WebGPU unavailable reason
            final fallbackDriver = _DiagnosticsProbeWebAudioDriver(
              backendMode: WebAudioBackendMode.scheduledBufferFallback,
              initialWebGpu: WebGpuComputeDiagnostics.unprobed,
              probedWebGpu: WebGpuComputeDiagnostics.unavailable(
                supported: false,
                backend: WebGpuComputeBackend.webgl2Fallback,
                reason: 'WebGPU requires a secure context (HTTPS or localhost)',
              ),
            );
            final fallbackCtrl = _openControllerWithDriver(fallbackDriver);

            await tester.pumpWidget(
              MaterialApp(
                home: Scaffold(
                  body: StudioThemeScope(
                    theme: StudioThemeData.nordicObsidian,
                    themeManager: fallbackCtrl.themeManager,
                    child: PreferencesModal(
                      key: ValueKey<String>(
                        'pref_audio_fallback_${viewport.width}',
                      ),
                      initialPreferences: fallbackCtrl.preferences,
                      onSavePreferences: (_) {},
                      controller: fallbackCtrl,
                      initialTabName: 'audio',
                      isWebOverride: true,
                    ),
                  ),
                ),
              ),
            );
            await tester.pump();
            final fallbackRowRect = tester.getRect(
              find.byKey(const Key('pref_audio_backend_status_row')),
            );
            final fallbackLabelFinder = find.byKey(
              const Key('pref_audio_backend_mode_label'),
            );
            final fallbackLabelRect = tester.getRect(fallbackLabelFinder);
            expect(
              tester.widget<Text>(fallbackLabelFinder).data,
              equals('Scheduled WebAudio'),
            );
            expect(
              tester.widget<Text>(fallbackLabelFinder).textAlign,
              equals(TextAlign.right),
            );
            expect(
              (fallbackRowRect.right - 8.0 - fallbackLabelRect.right).abs(),
              lessThanOrEqualTo(2.0),
              reason:
                  'Scheduled WebAudio label must align flush-right within 2px of row content edge at $viewport '
                  '(labelRight=${fallbackLabelRect.right}, expected=${fallbackRowRect.right - 8.0})',
            );

            await tester.pumpWidget(
              MaterialApp(
                home: Scaffold(
                  body: StudioThemeScope(
                    theme: StudioThemeData.nordicObsidian,
                    themeManager: fallbackCtrl.themeManager,
                    child: PreferencesModal(
                      key: ValueKey<String>(
                        'pref_video_fallback_${viewport.width}',
                      ),
                      initialPreferences: fallbackCtrl.preferences,
                      onSavePreferences: (_) {},
                      controller: fallbackCtrl,
                      initialTabName: 'video',
                      isWebOverride: true,
                    ),
                  ),
                ),
              ),
            );
            await tester.pump();
            await tester.pump();
            expect(
              tester
                  .widget<Text>(
                    find.byKey(const Key('pref_video_webgpu_status_label')),
                  )
                  .data,
              equals('WebGL2 Fallback'),
            );
            expect(
              tester
                  .widget<Text>(
                    find.byKey(const Key('pref_video_webgpu_status_detail')),
                  )
                  .data,
              equals('WebGPU requires a secure context (HTTPS or localhost)'),
            );
          }

          // C. Explicit probe exception surfaces non-empty error reason (never swallowed).
          _setViewport(tester, const Size(1440.0, 900.0));
          final errDriver = _DiagnosticsProbeWebAudioDriver(
            backendMode: WebAudioBackendMode.scheduledBufferFallback,
            initialWebGpu: WebGpuComputeDiagnostics.unprobed,
            probeError: StateError('GPU process crashed'),
          );
          final errCtrl = _openControllerWithDriver(errDriver);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: StudioThemeData.nordicObsidian,
                  themeManager: errCtrl.themeManager,
                  child: PreferencesModal(
                    key: const ValueKey<String>('pref_video_probe_error'),
                    initialPreferences: errCtrl.preferences,
                    onSavePreferences: (_) {},
                    controller: errCtrl,
                    initialTabName: 'video',
                    isWebOverride: true,
                  ),
                ),
              ),
            ),
          );
          await tester.pump();
          await tester.pump();
          expect(
            tester
                .widget<Text>(
                  find.byKey(const Key('pref_video_webgpu_status_detail')),
                )
                .data,
            contains('GPU process crashed'),
          );

          expect(
            layoutErrors,
            isEmpty,
            reason:
                'PreferencesModal diagnostics must render with zero overflow or layout errors: $layoutErrors',
          );
        } finally {
          FlutterError.onError = prevOnError;
        }
      },
    );

    test(
      '3. WebGPU device.lost recovery guard recovers on unexpected GPU loss, skips destroyed/disposed teardown, and web canvas wires lost listener',
      () {
        // Active widget + unexpected driver/GPU reset reasons -> recover!
        expect(
          shouldRecoverFromWebGpuDeviceLoss('unknown', disposed: false),
          isTrue,
        );
        expect(shouldRecoverFromWebGpuDeviceLoss('', disposed: false), isTrue);
        expect(
          shouldRecoverFromWebGpuDeviceLoss('   ', disposed: false),
          isTrue,
        );
        expect(
          shouldRecoverFromWebGpuDeviceLoss('driver_reset', disposed: false),
          isTrue,
        );

        // Intentional device.destroy() -> never re-init!
        expect(
          shouldRecoverFromWebGpuDeviceLoss('destroyed', disposed: false),
          isFalse,
        );
        expect(
          shouldRecoverFromWebGpuDeviceLoss('DESTROYED', disposed: false),
          isFalse,
        );
        expect(
          shouldRecoverFromWebGpuDeviceLoss(' destroyed ', disposed: false),
          isFalse,
        );

        // Disposed widget -> never re-init for any reason!
        expect(
          shouldRecoverFromWebGpuDeviceLoss('unknown', disposed: true),
          isFalse,
        );
        expect(shouldRecoverFromWebGpuDeviceLoss('', disposed: true), isFalse);
        expect(
          shouldRecoverFromWebGpuDeviceLoss('destroyed', disposed: true),
          isFalse,
        );

        // Verify web_gpu_shader_canvas_web.dart wires GPUDevice.lost recovery cleanly without bare dynamic.
        final webCanvasSrc =
            File(
              'lib/src/features/studio/web_gpu_shader_canvas_web.dart',
            ).readAsStringSync();
        expect(webCanvasSrc, contains("'lost'.toJS"));
        expect(webCanvasSrc, contains('identical(_gpuDevice, device)'));
        expect(webCanvasSrc, contains('shouldRecoverFromWebGpuDeviceLoss'));
        expect(webCanvasSrc, contains('_initOrRecompileGpuPipeline()'));
        expect(webCanvasSrc, contains('debugPrint'));
        expect(webCanvasSrc, isNot(contains(' dynamic')));
      },
    );
  });
}
