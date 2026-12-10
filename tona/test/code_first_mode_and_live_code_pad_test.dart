import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/midi/midi.dart';

import 'test_font_loader.dart';

final class _RecordingWebAudioDriver extends WebAudioDriver {
  final List<String> playedNotes = <String>[];
  final List<String> playedDrums = <String>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    playedNotes.add(noteName);
  }

  @override
  void noteOff(String noteName) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    playedDrums.add(drumType);
  }

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

const String _kCodePadTestSong = '''
bpm: 124
root: A2
scale: #minor

kick = Drum(#kick, gain: 0.78)
bass = PolySynth(waveform: #saw, cutoff: 260hz, res: 0.25, gain: 0.65).lpf(420hz, res: 0.35)
lead = PolySynth(waveform: #triangle, cutoff: 1800hz, gain: 0.55)

#intro 2bars {
    kick [X _ _ _  X _ _ _]
    bass [A2 _ _ _  G2 _ _ _]
}

#drop 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [A2 _ _ A2  _ _ C3 _  _ _ G2 _  _ _ E2 _]
    lead [_ _ E4 _  _ C4 _ _  A3 _ _ D4  _ _ B3 _]
}

song {
    #intro
    #drop
}
''';

Future<void> _setViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<void> _settle(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 220));
  await tester.pump(const Duration(milliseconds: 60));
}

Future<(TonaStudioController, _RecordingWebAudioDriver)> _createStudio(
  String tag,
) async {
  final dir = Directory.systemTemp.createTempSync('tona_code_pad_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final driver = _RecordingWebAudioDriver();
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: driver,
    initialScript: _kCodePadTestSong,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(_kCodePadTestSong, quantized: false);
  return (controller, driver);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  setUp(KeyboardMidiInputRouter.resetInstance);

  group('Code Pad — Unit math, UTF-8 mapping, startup URL & prefs', () {
    test('utf8ByteToUtf16Offset maps ASCII, BMP, and surrogate pairs', () {
      const sample = 'a°♪🥁z';
      // UTF-8 byte lengths: a=1, °=2 (3), ♪=3 (6), 🥁=4 (10), z=1 (11)
      // UTF-16 lengths:     a=1, °=1 (2), ♪=1 (3), 🥁=2 (5),  z=1 (6)
      expect(utf8ByteToUtf16Offset(sample, 0), equals(0));
      expect(utf8ByteToUtf16Offset(sample, 1), equals(1));
      expect(utf8ByteToUtf16Offset(sample, 3), equals(2));
      expect(utf8ByteToUtf16Offset(sample, 6), equals(3));
      expect(utf8ByteToUtf16Offset(sample, 10), equals(5));
      expect(utf8ByteToUtf16Offset(sample, 11), equals(6));
      expect(utf8ByteToUtf16Offset(sample, 99), equals(sample.length));
    });

    test(
      'log-Hz normalization, fine precision, drum cycle, and MIDI transpose',
      () {
        const hzLens = InCodeValueLens(
          span: SourceByteSpan(startByte: 0, endByte: 5, line: 1, column: 1),
          kind: InCodeTokenKind.numberUnit,
          rawText: '400hz',
          numericValue: 400.0,
          unit: 'hz',
          ownerId: 'bass',
          paramName: 'cutoff',
          minVal: 20.0,
          maxVal: 20000.0,
          stepVal: 1.0,
          defaultVal: 1000.0,
          allowedTags: <String>[],
        );
        expect(isLogarithmicInCodeLens(hzLens), isTrue);
        final norm = normalizeInCodeValue(hzLens, 400.0);
        expect(denormalizeInCodeValue(hzLens, norm), closeTo(400.0, 1e-4));

        final coarse = scrubLensValueForDelta(
          lens: hzLens,
          currentValue: 400.0,
          deltaPx: 60.0,
          finePrecision: false,
        );
        final fine = scrubLensValueForDelta(
          lens: hzLens,
          currentValue: 400.0,
          deltaPx: 60.0,
          finePrecision: true,
        );
        expect(coarse, greaterThan(fine));
        expect(fine, greaterThan(400.0));

        expect(nextDrumStepState(DrumStepState.off), equals(DrumStepState.hit));
        expect(
          nextDrumStepState(DrumStepState.hit),
          equals(DrumStepState.accent),
        );
        expect(
          nextDrumStepState(DrumStepState.accent),
          equals(DrumStepState.ghost),
        );
        expect(
          nextDrumStepState(DrumStepState.ghost),
          equals(DrumStepState.off),
        );
        expect(
          nextDrumStepState(DrumStepState.roll2),
          equals(DrumStepState.off),
        );

        expect(transposeMidiToNoteName(45, 3), equals('C3'));
        expect(transposeMidiToNoteName(126, 10), equals('G9'));
        expect(transposeMidiToNoteName(1, -10), equals('C-1'));

        const khzWithHzBounds = InCodeValueLens(
          span: SourceByteSpan(startByte: 0, endByte: 5, line: 1, column: 1),
          kind: InCodeTokenKind.numberUnit,
          rawText: '2.0khz',
          numericValue: 2.0,
          unit: 'khz',
          ownerId: 'bass',
          paramName: 'cutoff',
          minVal: 20.0,
          maxVal: 20000.0,
          stepVal: 1.0,
          defaultVal: 1000.0,
          allowedTags: <String>[],
        );
        const khzWithKhzBounds = InCodeValueLens(
          span: SourceByteSpan(startByte: 0, endByte: 5, line: 1, column: 1),
          kind: InCodeTokenKind.numberUnit,
          rawText: '2.0khz',
          numericValue: 2.0,
          unit: 'khz',
          ownerId: 'bass',
          paramName: 'cutoff',
          minVal: 0.02,
          maxVal: 20.0,
          stepVal: 0.01,
          defaultVal: 1.0,
          allowedTags: <String>[],
        );
        expect(
          effectiveInCodeLensValue(khzWithHzBounds, 2.0),
          closeTo(2000.0, 1e-6),
        );
        expect(
          effectiveInCodeLensValue(khzWithKhzBounds, 2.0),
          closeTo(2.0, 1e-6),
        );

        expect(formatCodePadBarBeat(0.0, '4/4'), equals('01.1.1'));
        expect(formatCodePadBarBeat(5.5, '4/4'), equals('02.2.3'));
        expect(formatCodePadBarBeat(3.0, '3/4'), equals('02.1.1'));
        expect(formatCodePadBarBeat(3.5, '7/8'), equals('02.1.1'));
        expect(formatCodePadBarBeat(3.0, '7/8'), equals('01.7.1'));
      },
    );

    test(
      'wrapped-line EOL gauge anchors to the last visual row without overlap',
      () {
        const longLine =
            'bass = PolySynth(waveform: #saw, cutoff: 260hz, res: 0.25, gain: 0.65).lpf(420hz, res: 0.35)';
        final ctrl = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _RecordingWebAudioDriver(),
          initialScript: longLine,
          initialIsPlaying: false,
        );
        addTearDown(ctrl.dispose);
        ctrl.loadScript(longLine, quantized: false);
        const style = TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: 13.5,
          height: 1.36,
          fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
        );
        final strut = StrutStyle.fromTextStyle(style, forceStrutHeight: true);
        final geom = computeCodePadGeometry(
          textSpan: const TextSpan(text: longLine, style: style),
          source: longLine,
          lines: const <String>[longLine],
          lens: ctrl.lens,
          stripColorsById: const <String, Color>{},
          style: style,
          strutStyle: strut,
          textScaler: TextScaler.noScaling,
          maxTextWidth: 460.0,
          caretMargin: 3.0,
          wordWrap: true,
          isLightMode: false,
          isMainFileSynced: true,
        );
        expect(geom.lineHeights.first, greaterThan(geom.singleRowHeight * 1.5));
        expect(geom.gauges, isNotEmpty);
        expect(geom.gauges.first.lineTopY, greaterThan(0.5));
        expect(
          geom.gauges.first.textRightX,
          greaterThan(CodePadConstants.eolGaugeGapPx),
        );
      },
    );

    test(
      'multi-span negative tokens merge same-line boxes & Euclidean [x(3, 8)] avoids bogus step tokens',
      () {
        const script =
            'bpm: 120\n'
            'kick = Drum(#kick).eq(peak1_gain: -3.2db)\n'
            'clap = Drum(#clap)\n'
            '#intro 2bars {\n'
            '  clap [x(3, 8)]\n'
            '}\n';
        final ctrl = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _RecordingWebAudioDriver(),
          initialScript: script,
          initialIsPlaying: false,
        );
        addTearDown(ctrl.dispose);
        ctrl.loadScript(script, quantized: false);
        const style = TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: 13.5,
          height: 1.36,
          fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
        );
        final strut = StrutStyle.fromTextStyle(style, forceStrutHeight: true);
        // Simulate TonaSyntaxTextController splitting `-` operator from `3.2db` literal!
        final minusPos = script.indexOf('-3.2db');
        final splitSpan = TextSpan(
          style: style,
          children: <InlineSpan>[
            TextSpan(text: script.substring(0, minusPos)),
            const TextSpan(
              text: '-',
              style: TextStyle(color: Color(0xFFFF8A5B)),
            ),
            const TextSpan(
              text: '3.2db',
              style: TextStyle(color: Color(0xFF60A5FA)),
            ),
            TextSpan(text: script.substring(minusPos + 6)),
          ],
        );
        final geom = computeCodePadGeometry(
          textSpan: splitSpan,
          source: script,
          lines: script.split('\n'),
          lens: ctrl.lens,
          stripColorsById: const <String, Color>{},
          style: style,
          strutStyle: strut,
          textScaler: TextScaler.noScaling,
          maxTextWidth: 900.0,
          caretMargin: 3.0,
          wordWrap: true,
          isLightMode: false,
          isMainFileSynced: true,
        );
        final negTok =
            geom.tokens
                .whereType<CodePadNumericToken>()
                .where((CodePadNumericToken t) => t.lens.rawText == '-3.2db')
                .single;
        // Must merge both `-` and `3.2db` spans (~6 chars wide, never just 1-char `-`).
        expect(negTok.contentRect.width, greaterThan(geom.monoCharWidth * 4.5));
        // Euclidean `[x(3, 8)]` must not emit bogus drum-step hitboxes on `x(3,` / `8)`,
        // while still exposing a bracket playhead rect and clickable EOL mini strip.
        expect(geom.tokens.whereType<CodePadDrumStepToken>(), isEmpty);
        expect(
          geom.patterns.where((CodePadPatternSpanRect p) => p.isDrum),
          isNotEmpty,
        );
        expect(
          geom.patterns
              .firstWhere((CodePadPatternSpanRect p) => p.isDrum)
              .stepRects,
          isEmpty,
        );
        expect(geom.gauges.whereType<CodePadDrumMiniStripGauge>(), isNotEmpty);
      },
    );

    test('resolveStartupCodeFirstMode & UserPrefs JSON round-trip', () {
      expect(
        resolveStartupCodeFirstMode(
          Uri.parse('https://example.com/?mode=code'),
          prefStartInCodeFirst: false,
          isEmbedMode: false,
        ),
        isTrue,
      );
      expect(
        resolveStartupCodeFirstMode(
          Uri.parse('https://example.com/#jam123?mode=code'),
          prefStartInCodeFirst: false,
          isEmbedMode: false,
        ),
        isTrue,
      );
      expect(
        resolveStartupCodeFirstMode(
          Uri.parse('https://example.com/?mode=code'),
          prefStartInCodeFirst: true,
          isEmbedMode: true,
        ),
        isFalse,
      );
      expect(
        resolveStartupCodeFirstMode(
          Uri.parse('https://example.com/'),
          prefStartInCodeFirst: true,
          isEmbedMode: false,
        ),
        isTrue,
      );

      // WebAudio negative dB FFT bins (-90..0 dB) and linear bins (0..1) both normalize cleanly
      expect(
        normalizeCodePadSpectrumBin(-90.0, isDbScale: true),
        closeTo(0.0, 1e-6),
      );
      expect(
        normalizeCodePadSpectrumBin(-45.0, isDbScale: true),
        closeTo(0.5, 1e-6),
      );
      expect(
        normalizeCodePadSpectrumBin(-18.0, isDbScale: true),
        closeTo(0.8, 1e-6),
      );
      expect(
        normalizeCodePadSpectrumBin(0.0, isDbScale: true),
        closeTo(1.0, 1e-6),
      );
      expect(
        normalizeCodePadSpectrumBin(0.65, isDbScale: false),
        closeTo(0.65, 1e-6),
      );
      expect(
        normalizeCodePadSpectrumBin(double.nan, isDbScale: true),
        equals(0.0),
      );

      const prefs = UserPrefs(
        startInCodeFirstMode: true,
        editorInlinePlayhead: false,
        editorInlineVizMode: CodePadInlineVizMode.expanded,
      );
      final roundTripped = UserPrefs.fromJson(prefs.toJson());
      expect(roundTripped.startInCodeFirstMode, isTrue);
      expect(roundTripped.editorInlinePlayhead, isFalse);
      expect(
        roundTripped.editorInlineVizMode,
        equals(CodePadInlineVizMode.expanded),
      );
    });
  });

  group('Code Pad — Full-stage mode, direct manipulation & visualizers', () {
    testWidgets(
      '1. Code-First mode expands full stage, seeks via playhead strip, restores docks, & boots cleanly on mobile',
      (WidgetTester tester) async {
        await _setViewport(tester, const Size(1440, 900));
        final (controller, _) = await _createStudio('full_stage');
        controller.dockingEngine
          ..setLeftCollapsed(false)
          ..setBottomCollapsed(false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settle(tester);

        await tester.tap(find.byKey(const Key('view_switcher_code')));
        await _settle(tester);
        expect(controller.isCodeFirstMode, isFalse);
        expect(
          find.byKey(CodePadConstants.playheadHairlineKey),
          findsOneWidget,
        );
        expect(find.byKey(CodePadConstants.playheadStripKey), findsNothing);

        final splitWidth =
            tester
                .getRect(find.byKey(const Key('tona_code_editor_panel_root')))
                .width;

        await tester.tap(find.byKey(CodePadConstants.codeFirstToggleKey));
        await _settle(tester);
        expect(controller.isCodeFirstMode, isTrue);
        expect(controller.dockingEngine.isLeftCollapsed, isTrue);
        expect(controller.dockingEngine.isBottomCollapsed, isTrue);
        expect(controller.dockingEngine.isRightCollapsed, isTrue);
        expect(find.byKey(CodePadConstants.playheadStripKey), findsOneWidget);
        expect(find.byKey(CodePadConstants.playheadReadoutKey), findsOneWidget);
        expect(
          find.byKey(CodePadConstants.masterScopeToggleKey),
          findsOneWidget,
        );

        final fullWidth =
            tester
                .getRect(find.byKey(const Key('tona_code_editor_panel_root')))
                .width;
        expect(fullWidth, greaterThan(splitWidth * 1.5));

        // Seek via clicking the center of the playhead strip timeline
        final stripRect = tester.getRect(
          find.byKey(CodePadConstants.playheadStripKey),
        );
        await tester.tapAt(Offset(stripRect.center.dx, stripRect.center.dy));
        await _settle(tester);
        expect(controller.transport.playheadBeat, greaterThan(1.0));

        // Toggle master sparkline Scope <-> FFT without error
        await tester.tap(find.byKey(CodePadConstants.masterScopeToggleKey));
        await _settle(tester);
        expect(tester.takeException(), isNull);

        // Exit Code-First -> previous dock states restored!
        await tester.tap(find.byKey(CodePadConstants.codeFirstToggleKey));
        await _settle(tester);
        expect(controller.isCodeFirstMode, isFalse);
        expect(controller.dockingEngine.isLeftCollapsed, isFalse);
        expect(controller.dockingEngine.isBottomCollapsed, isFalse);

        // Verify Command Palette exposes & executes Toggle Code-First Full-Stage Mode
        final shellState = tester.state<TonaLiveStudioAppState>(
          find.byType(TonaLiveStudioApp),
        );
        shellState.openCommandPalette();
        await _settle(tester);
        final paletteItem = find.text('Toggle Code-First Full-Stage Mode');
        if (paletteItem.evaluate().isEmpty) {
          final paletteInput = find.descendant(
            of: find.byType(CommandPaletteModal),
            matching: find.byType(TextField),
          );
          if (paletteInput.evaluate().isNotEmpty) {
            await tester.enterText(paletteInput.first, 'Code-First');
            await _settle(tester);
          }
        }
        expect(paletteItem, findsOneWidget);
        await tester.tap(paletteItem);
        await _settle(tester);
        expect(controller.isCodeFirstMode, isTrue);

        // Mobile 390x844 boot directly into Code-First mode
        await _setViewport(tester, const Size(390, 844));
        final (mobileCtrl, _) = await _createStudio('mobile_code_first');
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: mobileCtrl,
            initialShowCodeEditor: true,
            initialCodeFirstMode: true,
          ),
        );
        await _settle(tester);
        expect(mobileCtrl.isCodeFirstMode, isTrue);
        expect(
          find.byKey(const Key('mobile_code_editor_surface')),
          findsOneWidget,
        );
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      '2. Direct in-code numeric drag (edit & perform), #tag popover, note audition/transpose, drum step tap & section seek',
      (WidgetTester tester) async {
        await _setViewport(tester, const Size(1440, 900));
        final (controller, driver) = await _createStudio('direct_interact');
        expect(controller.bridge.isNativeFfiBound, isTrue);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
            initialCodeFirstMode: true,
          ),
        );
        await _settle(tester);

        // Edit mode starts readOnly == false
        final editField = tester.widget<TextField>(
          find.byKey(AppConstants.codeEditorTextFieldKey),
        );
        expect(editField.readOnly, isFalse);

        // Direct horizontal drag right on bass cutoff numeric literal in EDIT mode
        final cutoffIdx = controller.lens.inCodeValues.indexWhere(
          (InCodeValueLens v) =>
              v.ownerId == 'bass' &&
              v.paramName == 'cutoff' &&
              v.kind == InCodeTokenKind.numberUnit,
        );
        expect(cutoffIdx, greaterThanOrEqualTo(0));
        final origCutoff =
            controller.lens.inCodeValues[cutoffIdx].numericValue ?? 260.0;
        final cutoffFinder = find.byKey(
          Key('code_pad_num_bass_cutoff_$cutoffIdx'),
        );
        expect(cutoffFinder, findsOneWidget);

        final gesture = await tester.startGesture(
          tester.getCenter(cutoffFinder),
        );
        await gesture.moveBy(const Offset(65.0, 0.0));
        await tester.pump();
        expect(find.byKey(CodePadConstants.activeScrubHudKey), findsOneWidget);
        await gesture.up();
        await _settle(tester);

        final updatedCutoffLens = controller.lens.inCodeValues.firstWhere(
          (InCodeValueLens v) =>
              v.ownerId == 'bass' &&
              v.paramName == 'cutoff' &&
              v.kind == InCodeTokenKind.numberUnit,
        );
        final updatedCutoffHz =
            TonaUnit.parse(updatedCutoffLens.unit) == TonaUnit.khz
                ? (updatedCutoffLens.numericValue ?? 0.0) *
                    TonaUnit.khzToHzScale
                : (updatedCutoffLens.numericValue ?? 0.0);
        expect(updatedCutoffHz, greaterThan(origCutoff + 50.0));
        expect(controller.lens.diagnostics, isEmpty);

        // Verify re-normalizing & re-dragging a kHz literal with Hz bounds never collapses or jumps to 20kHz
        expect(
          normalizeInCodeValue(
            updatedCutoffLens,
            updatedCutoffLens.numericValue ?? 0.0,
          ),
          greaterThan(0.45),
        );
        final secondCutoffIdx = controller.lens.inCodeValues.indexOf(
          updatedCutoffLens,
        );
        final secondCutoffFinder = find.byKey(
          Key('code_pad_num_bass_cutoff_$secondCutoffIdx'),
        );
        final g2 = await tester.startGesture(
          tester.getCenter(secondCutoffFinder),
        );
        // Exceed Flutter touch kPanSlop (36.0 px)
        await g2.moveBy(const Offset(48.0, 0.0));
        await tester.pump();
        expect(find.text('0.00khz'), findsNothing);
        await g2.up();
        await _settle(tester);
        final afterSecondLens = controller.lens.inCodeValues.firstWhere(
          (InCodeValueLens v) =>
              v.ownerId == 'bass' &&
              v.paramName == 'cutoff' &&
              v.kind == InCodeTokenKind.numberUnit,
        );
        final afterSecondHz =
            TonaUnit.parse(afterSecondLens.unit) == TonaUnit.khz
                ? (afterSecondLens.numericValue ?? 0.0) * TonaUnit.khzToHzScale
                : (afterSecondLens.numericValue ?? 0.0);
        expect(afterSecondHz, greaterThan(updatedCutoffHz));
        expect(afterSecondHz, lessThan(18000.0));

        // Enable Play / Tweak Lock -> TextField becomes readOnly
        await tester.tap(find.byKey(CodePadConstants.playLockToggleKey));
        await _settle(tester);
        expect(controller.isCodePadPerformMode, isTrue);
        expect(
          tester
              .widget<TextField>(
                find.byKey(AppConstants.codeEditorTextFieldKey),
              )
              .readOnly,
          isTrue,
        );

        // Double-tap numeric token in perform mode resets to Rust defaultVal (1000hz)
        final resetCutoffIdx = controller.lens.inCodeValues.indexWhere(
          (InCodeValueLens v) =>
              v.ownerId == 'bass' &&
              v.paramName == 'cutoff' &&
              v.kind == InCodeTokenKind.numberUnit,
        );
        final resetTarget = controller.lens.inCodeValues[resetCutoffIdx];
        final resetFinder = find.byKey(
          Key('code_pad_num_bass_cutoff_$resetCutoffIdx'),
        );
        await tester.tap(resetFinder);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(resetFinder);
        await _settle(tester);
        final afterResetLens = controller.lens.inCodeValues.firstWhere(
          (InCodeValueLens v) =>
              v.ownerId == 'bass' &&
              v.paramName == 'cutoff' &&
              v.kind == InCodeTokenKind.numberUnit,
        );
        final afterResetHz = effectiveInCodeLensValue(
          afterResetLens,
          afterResetLens.numericValue ?? 0.0,
        );
        expect(afterResetHz, closeTo(resetTarget.defaultVal, 10.0));
        expect(controller.lens.diagnostics, isEmpty);

        // Tap #tag (`#saw`) -> open inline popover -> pick a different waveform tag
        final waveIdx = controller.lens.inCodeValues.indexWhere(
          (InCodeValueLens v) =>
              v.ownerId == 'bass' &&
              v.paramName == 'waveform' &&
              v.kind == InCodeTokenKind.symbolTag,
        );
        expect(waveIdx, greaterThanOrEqualTo(0));
        final waveLens = controller.lens.inCodeValues[waveIdx];
        final altTag = waveLens.allowedTags
            .map((String s) => s.replaceFirst('#', ''))
            .firstWhere((String s) => s != waveLens.tagValue);
        await tester.tap(
          find.byKey(Key('code_pad_tag_bass_waveform_$waveIdx')),
        );
        await _settle(tester);
        expect(
          find.byKey(CodePadConstants.inlineTagPopoverKey),
          findsOneWidget,
        );
        // External source change or tab switch dismisses stale tag popover automatically
        controller.spawnTrackFile('tracks/01_stem.tona');
        await _settle(tester);
        expect(find.byKey(CodePadConstants.inlineTagPopoverKey), findsNothing);
        controller.selectTrackFile('main.tona');
        await _settle(tester);
        await tester.tap(
          find.byKey(Key('code_pad_tag_bass_waveform_$waveIdx')),
        );
        await _settle(tester);
        await tester.tap(
          find.byKey(Key('code_pad_tag_option_waveform_$altTag')),
        );
        await _settle(tester);
        expect(controller.sourceCode, contains('waveform: #$altTag'));
        expect(controller.lens.diagnostics, isEmpty);

        // Rapid triple-tap on melodic note token auditions every single tap (never erases!)
        final melStepFinder = find.byKey(const Key('code_pad_mel_0_0'));
        expect(melStepFinder, findsOneWidget);
        driver.playedNotes.clear();
        for (int tap = 0; tap < 3; tap++) {
          await tester.tap(melStepFinder);
          await tester.pump(const Duration(milliseconds: 30));
        }
        expect(driver.playedNotes.length, equals(3));
        expect(controller.lens.melodicSequences[0].steps[0].isRest, isFalse);

        // Drag vertically UP on melodic note token (`A2` -> transpose up +3 st -> `C3`)
        final origMidi =
            controller.lens.melodicSequences[0].steps[0].primaryMidi!;
        final pitchGesture = await tester.startGesture(
          tester.getCenter(melStepFinder),
        );
        await pitchGesture.moveBy(const Offset(0.0, -50.0));
        await tester.pump();
        expect(find.byKey(CodePadConstants.activeScrubHudKey), findsOneWidget);
        await pitchGesture.up();
        await _settle(tester);
        final nextMidi =
            controller.lens.melodicSequences[0].steps[0].primaryMidi!;
        expect(nextMidi, greaterThan(origMidi));
        expect(controller.lens.diagnostics, isEmpty);

        // Tap rest drum step (`kick` pattern 0, step 1) -> toggles to hit (`x`) + auditions
        driver.playedDrums.clear();
        final drumStepFinder = find.byKey(const Key('code_pad_drum_0_1'));
        expect(drumStepFinder, findsOneWidget);
        expect(
          controller.lens.drumPatterns[0].steps[1].state,
          equals(DrumStepState.off),
        );
        await tester.tap(drumStepFinder);
        await _settle(tester);
        expect(
          controller.lens.drumPatterns[0].steps[1].state,
          equals(DrumStepState.hit),
        );
        expect(driver.playedDrums, isNotEmpty);
        expect(controller.lens.diagnostics, isEmpty);

        // Sweep-paint horizontally across rest steps 2 and 3 in one fast swipe
        final step2Center = tester.getCenter(
          find.byKey(const Key('code_pad_drum_0_2')),
        );
        final step3Center = tester.getCenter(
          find.byKey(const Key('code_pad_drum_0_3')),
        );
        final sweep = await tester.startGesture(step2Center);
        await sweep.moveTo(step3Center);
        await sweep.up();
        await _settle(tester);
        expect(
          controller.lens.drumPatterns[0].steps[2].state,
          equals(DrumStepState.hit),
        );
        expect(
          controller.lens.drumPatterns[0].steps[3].state,
          equals(DrumStepState.hit),
        );
        expect(controller.lens.diagnostics, isEmpty);

        // Tap `#drop` section header -> seeks transport to `#drop`'s start beat
        final dropSec = controller.lens.sections.firstWhere(
          (SectionLens s) => s.name.replaceFirst('#', '') == 'drop',
        );
        await tester.tap(
          find.byKey(Key('code_pad_sec_drop_${dropSec.statementSpan.line}')),
        );
        await _settle(tester);
        expect(
          controller.transport.playheadBeat,
          closeTo(dropSec.startBeat, 0.01),
        );
      },
    );

    testWidgets(
      '3. 60 FPS inline playhead keeps TextSpan spanComputationCount flat, EOL gauges expand interactive dock, & light/dark + prefs stay clean',
      (WidgetTester tester) async {
        await _setViewport(tester, const Size(1440, 900));
        final (controller, _) = await _createStudio('playhead_and_viz');

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
            initialCodeFirstMode: true,
          ),
        );
        await _settle(tester);

        final textField = tester.widget<TextField>(
          find.byKey(AppConstants.codeEditorTextFieldKey),
        );
        final syntaxCtrl = textField.controller! as TonaSyntaxTextController;
        final baselineComputations = syntaxCtrl.spanComputationCount;

        // Stream 120 live telemetry frames with active_source_spans, peaks, scope & FFT
        final dropStartByte = controller.sourceCode.indexOf('E4');
        for (int f = 0; f < 120; f++) {
          controller.telemetryNotifier.value = RuntimeTelemetryFrame(
            currentBeat: 8.0 + (f * 0.0625),
            bpm: 124.0,
            isRunning: true,
            loopLengthBeats: 24.0,
            activeSection: 'drop',
            peakL: 0.62,
            peakR: 0.58,
            rmsL: 0.35,
            rmsR: 0.33,
            phaseCorrelation: 0.85,
            scopeSamples: List<double>.generate(
              64,
              (int i) => ((i + f) % 16 - 8) / 16.0,
            ),
            spectrumBins: List<double>.generate(32, (int i) => (32 - i) / 48.0),
            trackPeaks: const <String, (double, double)>{
              'kick': (0.85, 0.82),
              'bass': (0.64, 0.61),
              'lead': (0.48, 0.52),
            },
            activeSourceSpans: <(int, int, double)>[
              if (dropStartByte >= 0)
                (dropStartByte, dropStartByte + 2, 8.0 + f * 0.0625 + 0.25),
            ],
          );
          await tester.pump(const Duration(milliseconds: 16));
        }

        // Zero TextSpan relayouts across 120 live playback frames!
        expect(syntaxCtrl.spanComputationCount, equals(baselineComputations));
        expect(
          find.byKey(CodePadConstants.playheadOverlayPaintKey),
          findsOneWidget,
        );
        expect(
          find.byKey(CodePadConstants.gutterProgressPaintKey),
          findsOneWidget,
        );

        // Compact EOL gauges render cleanly in full stage -> click drum_0 gauge to expand dock
        final drumGauge = find.byKey(const Key('code_pad_eol_gauge_drum_0'));
        expect(drumGauge, findsOneWidget);
        expect(find.byKey(CodePadConstants.inlineVizDockKey), findsNothing);

        await tester.tap(drumGauge);
        await _settle(tester);
        expect(find.byKey(CodePadConstants.inlineVizDockKey), findsOneWidget);
        expect(
          find.byKey(const Key('code_pad_viz_strip_drum_0')),
          findsOneWidget,
        );

        // Toggle drum step 2 directly inside the expanded inline visualizer strip
        await tester.tap(find.byKey(const Key('code_pad_viz_drum_step_0_2')));
        await _settle(tester);
        expect(
          controller.lens.drumPatterns[0].steps[2].state,
          equals(DrumStepState.hit),
        );

        // Cycle viz mode: compact -> expanded -> verify master scope & melody +1 transpose -> off
        await tester.tap(find.byKey(CodePadConstants.inlineVizToggleKey));
        await _settle(tester);
        expect(
          controller.preferencesVm.editorInlineVizMode,
          equals(CodePadInlineVizMode.expanded),
        );
        expect(
          find.byKey(const Key('code_pad_viz_strip_scope_master')),
          findsOneWidget,
        );

        // Cycle to off -> hides both EOL gauges AND pinned dock (while remembering pins for compact)
        // and releases spectral telemetry cleanly.
        expect(controller.hasActiveSpectralConsumer, isTrue);
        final melGauge = find.byKey(const Key('code_pad_eol_gauge_mel_0'));
        expect(melGauge, findsOneWidget);
        await tester.tap(find.byKey(CodePadConstants.inlineVizToggleKey));
        await _settle(tester);
        expect(
          controller.preferencesVm.editorInlineVizMode,
          equals(CodePadInlineVizMode.off),
        );
        expect(controller.hasActiveSpectralConsumer, isFalse);
        expect(drumGauge, findsNothing);
        expect(find.byKey(CodePadConstants.inlineVizDockKey), findsNothing);

        // Return to compact -> pinned drum_0 strip reappears cleanly; unpin drum_0, pin mel_0 & test +1 transpose
        await tester.tap(find.byKey(CodePadConstants.inlineVizToggleKey));
        await _settle(tester);
        expect(
          find.byKey(const Key('code_pad_viz_strip_drum_0')),
          findsOneWidget,
        );
        await tester.tap(drumGauge);
        await _settle(tester);
        await tester.tap(melGauge);
        await _settle(tester);
        final beforeMelMidi =
            controller.lens.melodicSequences[0].steps[0].primaryMidi!;
        await tester.tap(find.byKey(const Key('code_pad_viz_mel_up_0')));
        await _settle(tester);
        expect(
          controller.lens.melodicSequences[0].steps[0].primaryMidi,
          equals(beforeMelMidi + 1),
        );

        // Unpin mel_0, pin bass filter gauge & tap right/upper side of 2D Bode curve -> rewrites cutoff & res
        await tester.tap(melGauge);
        await _settle(tester);
        final filterGauge = find.byKey(
          const Key('code_pad_eol_gauge_filter_bass'),
        );
        expect(filterGauge, findsOneWidget);
        await tester.tap(filterGauge);
        await _settle(tester);
        final filterCanvas = find.byKey(
          const Key('code_pad_viz_filter_canvas_bass'),
        );
        expect(filterCanvas, findsOneWidget);
        final beforeFlt = controller.lens.filterLenses.firstWhere(
          (TrackFilterLens f) => f.trackId == 'bass',
        );
        final fRect = tester.getRect(filterCanvas);
        await tester.tapAt(
          Offset(
            fRect.left + fRect.width * 0.80,
            fRect.top + fRect.height * 0.20,
          ),
        );
        await _settle(tester);
        final afterFlt = controller.lens.filterLenses.firstWhere(
          (TrackFilterLens f) => f.trackId == 'bass',
        );
        expect(afterFlt.cutoffHz, greaterThan(beforeFlt.cutoffHz + 200.0));
        expect(afterFlt.resonance, greaterThan(beforeFlt.resonance));
        expect(controller.lens.diagnostics, isEmpty);

        // Unpin filter gauge and cycle compact -> expanded -> off cleanly (rapid taps never hijack)
        await tester.tap(filterGauge);
        await _settle(tester);
        expect(find.byKey(CodePadConstants.inlineVizDockKey), findsNothing);
        final vizBtn = find.byKey(CodePadConstants.inlineVizToggleKey);
        await tester.tap(vizBtn);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(vizBtn);
        await _settle(tester);
        expect(
          controller.preferencesVm.editorInlineVizMode,
          equals(CodePadInlineVizMode.off),
        );
        expect(find.byKey(CodePadConstants.inlineVizDockKey), findsNothing);

        // Verify .tona source stays 100% pure (zero inline viz comment/directive pollution)
        expect(controller.sourceCode, isNot(contains('// viz')));
        expect(controller.sourceCode, isNot(contains('@viz')));
        expect(controller.lens.diagnostics, isEmpty);

        // Toggle inline playhead preference off
        await tester.tap(find.byKey(CodePadConstants.inlinePlayheadToggleKey));
        await _settle(tester);
        expect(controller.preferencesVm.editorInlinePlayhead, isFalse);

        // Open Preferences -> verify Code Pad & Live Coding settings exist in Display & Input tab
        await tester.tap(find.byKey(AppConstants.preferencesButtonKey));
        await _settle(tester);
        final displayTab = find.text('Display & Input');
        if (displayTab.evaluate().isNotEmpty) {
          await tester.tap(displayTab.first);
          await _settle(tester);
        }
        final prefScrollable =
            find
                .descendant(
                  of: find.byType(PreferencesModal),
                  matching: find.byType(Scrollable),
                )
                .last;
        await tester.scrollUntilVisible(
          find.byKey(CodePadConstants.prefInlineVizDropdownKey),
          160.0,
          scrollable: prefScrollable,
        );
        expect(
          find.byKey(CodePadConstants.prefCodeFirstSwitchKey),
          findsOneWidget,
        );
        expect(
          find.byKey(CodePadConstants.prefInlinePlayheadSwitchKey),
          findsOneWidget,
        );
        expect(
          find.byKey(CodePadConstants.prefInlineVizDropdownKey),
          findsOneWidget,
        );

        // Close dialog & verify Light mode + Tablet viewport sanity (zero overflow / exceptions)
        final closeBtn = find.text('Done');
        if (closeBtn.evaluate().isNotEmpty) {
          await tester.tap(closeBtn.first);
        } else {
          final navState = tester.state<NavigatorState>(
            find.byType(Navigator).last,
          );
          navState.pop();
        }
        await _settle(tester);
        controller.setTheme(StudioThemeMode.abletonLight);
        await _setViewport(tester, const Size(820, 1180));
        await _settle(tester);
        expect(tester.takeException(), isNull);
      },
    );
  });
}
