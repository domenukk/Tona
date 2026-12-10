import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'test_font_loader.dart';

final class _SilentWebAudioDriver extends WebAudioDriver {
  @override
  void init() {}

  @override
  void loadScript(String sourceCode) {}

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
}

const String _kMissingPluginScript =
    'bpm: 120\n'
    'lead = Vst3("/nonexistent/MissingSynth.vst3")\n'
    '#intro 1bar {\n'
    '    lead [C4 _ E4 _]\n'
    '}\n';

const String _kMissingVocalModelScript =
    'bpm: 120\n'
    'vox = Voice(model: #flm_rvq)\n'
    '#intro 1bar {\n'
    '    vox [C4 _ E4 _] "la la"\n'
    '}\n';

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> _createNativeController(
  String tag,
  String script,
) async {
  final dir = Directory.systemTemp.createTempSync('tona_missing_cap_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  expect(controller.bridge.isNativeFfiBound, isTrue);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

TonaDocumentLens _lensWithDiagnostics(
  TonaDocumentLens base,
  List<TonaDiagnostic> diagnostics,
) => TonaDocumentLens(
  bpm: base.bpm,
  root: base.root,
  scale: base.scale,
  scalePitches: base.scalePitches,
  chromaticPitches: base.chromaticPitches,
  semanticTokens: TonaSyntaxTextController.tokenizeSource(
    _kMissingPluginScript,
  ),
  diagnostics: diagnostics,
  inCodeValues: const <InCodeValueLens>[
    InCodeValueLens(
      span: SourceByteSpan(startByte: 5, endByte: 8, line: 1, column: 6),
      kind: InCodeTokenKind.numberUnit,
      rawText: '120',
      numericValue: 120.0,
      unit: '',
      ownerId: 'global',
      paramName: 'bpm',
      minVal: 20.0,
      maxVal: 300.0,
      stepVal: 1.0,
      defaultVal: 120.0,
      allowedTags: <String>[],
    ),
  ],
  melodicSequences: base.melodicSequences,
  drumPatterns: base.drumPatterns,
  sections: base.sections,
  instruments: base.instruments,
);

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'MissingCapabilityBanner prompts in Invisible Studio Mode and switches Ignore / Replace / Strict / Dismiss',
    (WidgetTester tester) async {
      await _configureViewport(tester, const Size(1440, 900));
      final controller = await _createNativeController(
        'plugin',
        _kMissingPluginScript,
      );

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();

      // 1. Default Error policy blocks missing plugin and shows banner even with Code Drawer closed.
      expect(find.byKey(MissingCapabilityBanner.bannerKey), findsOneWidget);
      expect(
        find.byKey(MissingCapabilityBanner.ignoreButtonKey),
        findsOneWidget,
      );
      expect(
        find.byKey(MissingCapabilityBanner.replaceButtonKey),
        findsOneWidget,
      );
      expect(
        find.byKey(MissingCapabilityBanner.downloadButtonKey),
        findsNothing,
      );
      expect(controller.blockingMissingCapabilityErrors, isNotEmpty);

      // 2. Tap Ignore -> switches Rust policy to Ignore, clears errors, surfaces Strict button,
      //    and offline WAV export succeeds cleanly instead of failing on the missing plugin.
      await tester.tap(find.byKey(MissingCapabilityBanner.ignoreButtonKey));
      await tester.pumpAndSettle();
      expect(
        controller.missingCapabilityPolicy,
        MissingCapabilityPolicy.ignore,
      );
      expect(controller.blockingMissingCapabilityErrors, isEmpty);
      expect(
        find.byKey(MissingCapabilityBanner.strictButtonKey),
        findsOneWidget,
      );
      final ignWavResp = controller.bridge
          .executeNativeCommandSync(const <String, dynamic>{
            'cmd': 'render_offline_audio',
            'duration_seconds': 0.25,
            'sample_rate': 24000,
            'bit_depth': 16,
          });
      expect(ignWavResp['status'], 'offline_audio_rendered');

      // 3. Tap Replace -> switches Rust policy to Replace and offline WAV export succeeds.
      await tester.tap(find.byKey(MissingCapabilityBanner.replaceButtonKey));
      await tester.pumpAndSettle();
      expect(
        controller.missingCapabilityPolicy,
        MissingCapabilityPolicy.replace,
      );
      expect(controller.blockingMissingCapabilityErrors, isEmpty);
      final repWavResp = controller.bridge
          .executeNativeCommandSync(const <String, dynamic>{
            'cmd': 'render_offline_audio',
            'duration_seconds': 0.25,
            'sample_rate': 24000,
            'bit_depth': 16,
          });
      expect(repWavResp['status'], 'offline_audio_rendered');

      // 4. Tap Strict -> returns to MissingCapabilityPolicy.error and surfaces blocking error.
      await tester.tap(find.byKey(MissingCapabilityBanner.strictButtonKey));
      await tester.pumpAndSettle();
      expect(controller.missingCapabilityPolicy, MissingCapabilityPolicy.error);
      expect(controller.blockingMissingCapabilityErrors, isNotEmpty);

      // 5. Missing neural vocal model additionally surfaces the primary Download button.
      controller.loadScript(_kMissingVocalModelScript, quantized: false);
      await tester.pumpAndSettle();
      expect(find.byKey(MissingCapabilityBanner.bannerKey), findsOneWidget);
      expect(
        find.byKey(MissingCapabilityBanner.downloadButtonKey),
        findsOneWidget,
      );

      // 6. Dismiss hides banner for the current signature cleanly.
      await tester.tap(find.byKey(MissingCapabilityBanner.dismissButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(MissingCapabilityBanner.bannerKey), findsNothing);
    },
  );

  testWidgets(
    'MissingCapabilityBanner renders quiet frozen-stem info note and stale-stem suffix',
    (WidgetTester tester) async {
      await _configureViewport(tester, const Size(1440, 900));
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        ),
        webAudioDriver: _SilentWebAudioDriver(),
        initialScript: _kMissingPluginScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();

      // Quiet info note: fresh frozen stem playing under strict Error hides Ignore/Replace chips.
      final quietLens = _lensWithDiagnostics(controller.lens, <TonaDiagnostic>[
        TonaDiagnostic(
          message:
              "HostCapabilityUnavailable: Native plugin '/nonexistent/MissingSynth.vst3' — playing the frozen stem for 'lead'",
          line: 2,
          column: 1,
          severity: 'warning',
          suggestion: null,
          code: DiagnosticCodeKind.hostCapabilityUnavailable.wireValue,
        ),
      ]);
      const quietSource = '// frozen\n$_kMissingPluginScript';
      controller.handleIncomingCollabBridgeEvent(
        EditAppliedBridgeEvent(
          revision: 99,
          sha256Hex: 'frozen_quiet',
          authorPeerId: 'peer_test',
          description: 'frozen stem active',
          rebasedStartByte: 0,
          rebasedEndByte: 0,
          replacementText: quietSource,
          source: quietSource,
          lens: quietLens,
        ),
      );
      await tester.pumpAndSettle();

      expect(controller.isQuietFrozenStemInfoBanner, isTrue);
      expect(find.byKey(MissingCapabilityBanner.bannerKey), findsOneWidget);
      expect(
        find.text('Playing frozen stem for 1 unavailable track'),
        findsOneWidget,
      );
      expect(find.byKey(MissingCapabilityBanner.ignoreButtonKey), findsNothing);
      expect(
        find.byKey(MissingCapabilityBanner.replaceButtonKey),
        findsNothing,
      );
      expect(
        find.byKey(MissingCapabilityBanner.dismissButtonKey),
        findsOneWidget,
      );

      // Stale stem warning alongside blocking error surfaces suffix and restores action chips.
      final staleLens = _lensWithDiagnostics(controller.lens, <TonaDiagnostic>[
        TonaDiagnostic(
          message:
              "Frozen stem 'frozen/lead.flac' for track 'lead' is stale (track dependencies changed)",
          line: 1,
          column: 1,
          severity: 'warning',
          suggestion: null,
          code: DiagnosticCodeKind.hostCapabilityUnavailable.wireValue,
        ),
        TonaDiagnostic(
          message:
              "HostCapabilityUnavailable: Native plugin '/nonexistent/MissingSynth.vst3' not found",
          line: 2,
          column: 1,
          severity: 'error',
          suggestion: null,
          code: DiagnosticCodeKind.hostCapabilityUnavailable.wireValue,
        ),
      ]);
      const staleSource = '// stale\n$_kMissingPluginScript';
      controller.handleIncomingCollabBridgeEvent(
        EditAppliedBridgeEvent(
          revision: 100,
          sha256Hex: 'frozen_stale',
          authorPeerId: 'peer_test',
          description: 'stale stem warning',
          rebasedStartByte: 0,
          rebasedEndByte: 0,
          replacementText: staleSource,
          source: staleSource,
          lens: staleLens,
        ),
      );
      await tester.pumpAndSettle();

      expect(controller.isQuietFrozenStemInfoBanner, isFalse);
      expect(
        find.text(
          'Missing external plugin on this device · frozen stem out of date',
        ),
        findsOneWidget,
      );
      expect(
        find.byKey(MissingCapabilityBanner.ignoreButtonKey),
        findsOneWidget,
      );
      expect(
        find.byKey(MissingCapabilityBanner.replaceButtonKey),
        findsOneWidget,
      );
    },
  );
}
