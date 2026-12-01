import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';

import 'test_font_loader.dart';

class _RecordingWebAudioDriver extends WebAudioDriver {
  final List<double> bpmUpdates = <double>[];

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
  void setBpm(double bpm) => bpmUpdates.add(bpm);
  @override
  void setFilterCutoff(double hz) {}
  @override
  void setResonance(double q) {}
}

const Size _desktopSize = Size(1600, 900);
const Duration _postDebounceWait = Duration(milliseconds: 280);
const String _sampleScript = '''bpm: 128
root: C3
scale: #minor

sub = PolySynth(waveform: #sine, cutoff: 140hz)
lead = PolySynth(waveform: #saw, cutoff: 1.45khz)

#intro 4bars {
    sub [C2 _ C2 _]
    lead [C4 Eb4 G4 Bb4]
}

#drop 4bars {
    sub [C2 C2 Eb2 C2]
    lead [C5 Bb4 G4 Eb4]
}

song {
    #intro
    #drop
}
''';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    await loadRealTestFonts();
  });

  test('instant completions stay scoped on assignment RHS and dot-chaining', () {
    final modules = <ModuleCatalogEntry>[
      const ModuleCatalogEntry(
        canonicalName: 'PolySynth',
        category: 'Synth',
        description: 'Polyphonic synth',
        aliases: <String>['PolySynth'],
        parameters: <ModuleParameterSpec>[
          ModuleParameterSpec(
            name: 'cutoff',
            minValue: 20.0,
            maxValue: 20000.0,
            defaultValue: 1200.0,
            unit: 'Hz',
            aliases: <String>[],
          ),
        ],
      ),
      const ModuleCatalogEntry(
        canonicalName: 'Osc',
        category: 'Oscillator',
        description: 'Waveform oscillator',
        aliases: <String>['Osc'],
        parameters: <ModuleParameterSpec>[],
      ),
    ];

    const rhsSrc = 'bpm: 128\narp = ';
    final rhsItems = TonaStudioControllerDelegates.computeInstantCompletions(
      rhsSrc,
      rhsSrc.length,
      modules: modules,
    );
    expect(rhsItems.any((i) => i.label == 'PolySynth'), isTrue);
    expect(rhsItems.any((i) => i.label == 'Osc'), isTrue);
    expect(
      rhsItems.any((i) => i.kind == 'parameter'),
      isFalse,
      reason:
          'Assignment RHS instant completions must not dump raw parameter names',
    );

    const dotSrc = 'pad2 = Osc().';
    final dotItems = TonaStudioControllerDelegates.computeInstantCompletions(
      dotSrc,
      dotSrc.length,
      modules: modules,
    );
    expect(dotItems.any((i) => i.label == 'lpf'), isTrue);
    expect(dotItems.any((i) => i.label == 'reverb'), isTrue);
    expect(dotItems.any((i) => i.label == 'gain'), isTrue);
    expect(dotItems.any((i) => i.label == 'notes'), isFalse);
    expect(dotItems.any((i) => i.label == 'play'), isFalse);
  });

  testWidgets(
    'TonaSyntaxTextController switches to lexical highlighting whenever text outruns stale Rust tokens',
    (WidgetTester tester) async {
      final ctrl = TonaSyntaxTextController(text: 'bpm: 128\narp = PolySynth');
      addTearDown(ctrl.dispose);

      // Seed Rust tokens for the ORIGINAL text.
      ctrl.updateSyntaxMetadata(
        tokens: <SemanticToken>[
          const SemanticToken(
            line: 1,
            column: 1,
            length: 3,
            kind: SemanticTokenKind.property,
          ),
          const SemanticToken(
            line: 2,
            column: 7,
            length: 9,
            kind: SemanticTokenKind.type,
          ),
        ],
        diagnostics: const <TonaDiagnostic>[],
        source: 'bpm: 128\narp = PolySynth',
      );

      late TextSpan staleSpan;
      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (BuildContext context) {
              // Simulate live typing on line 1 BEFORE Rust tokens catch up.
              ctrl.text = 'bpm: 148\n// live comment\narp = PolySynth';
              staleSpan = ctrl.buildTextSpan(
                context: context,
                style: const TextStyle(color: Colors.white),
                withComposing: false,
              );
              return const SizedBox.shrink();
            },
          ),
        ),
      );

      final children = staleSpan.children ?? const <InlineSpan>[];
      final commentSpan = children.whereType<TextSpan>().firstWhere(
        (TextSpan s) => (s.text ?? '').contains('// live comment'),
        orElse: () => const TextSpan(),
      );
      expect(
        commentSpan.text,
        contains('// live comment'),
        reason:
            'Live typed comment must highlight immediately via lexical fallback',
      );
      expect(commentSpan.style?.color, equals(SemanticTokenKind.comment.color));
    },
  );

  testWidgets(
    'auto-pair (), fast completion accept, BPM code edit, and playback section-follow preserve caret and text',
    (WidgetTester tester) async {
      tester.view.physicalSize = _desktopSize;
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final audio = _RecordingWebAudioDriver();
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: audio,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(
        _sampleScript,
        quantized: false,
        isProjectSwitch: true,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 720,
              height: 600,
              child: TonaCodeEditorPanel(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final fieldFinder = find.byKey(AppConstants.codeEditorTextFieldKey);
      await tester.tap(fieldFinder);
      await tester.pump();

      final tf = tester.widget<TextField>(fieldFinder);
      final textCtrl = tf.controller!;
      final baseLen = textCtrl.text.length;

      // 1. Simulate incremental typing `pad2 = Osc` (triggers 180 ms compile debounce),
      //    then IMMEDIATELY press `(` so auto-pair inserts `()`.
      final withPrefix = '${textCtrl.text}\npad2 = Osc';
      await tester.enterText(fieldFinder, withPrefix);
      textCtrl.selection = TextSelection.collapsed(offset: withPrefix.length);
      await tester.pump(const Duration(milliseconds: 20));

      await tester.sendKeyDownEvent(
        LogicalKeyboardKey.digit9,
        physicalKey: PhysicalKeyboardKey.digit9,
        character: '(',
      );
      await tester.sendKeyUpEvent(
        LogicalKeyboardKey.digit9,
        physicalKey: PhysicalKeyboardKey.digit9,
      );
      await tester.pump(const Duration(milliseconds: 20));
      expect(textCtrl.text, contains('pad2 = Osc()'));

      // Wait strictly past the 180 ms debounce window -> `()` MUST survive!
      await tester.pump(_postDebounceWait);
      expect(
        textCtrl.text,
        contains('pad2 = Osc()'),
        reason: 'Stale compile debounce timer must never erase auto-paired ()',
      );

      // 1b. Typing `)` to skip over the auto-paired `)` must dismiss the completion popup.
      await tester.sendKeyDownEvent(
        LogicalKeyboardKey.digit0,
        physicalKey: PhysicalKeyboardKey.digit0,
        character: ')',
      );
      await tester.sendKeyUpEvent(
        LogicalKeyboardKey.digit0,
        physicalKey: PhysicalKeyboardKey.digit0,
      );
      await tester.pump(const Duration(milliseconds: 20));
      expect(
        find.textContaining('Tona Completions'),
        findsNothing,
        reason:
            'Closing a call by skipping past `)` must dismiss the completion popup',
      );

      // 2. Background playback section transition (`focusScript: false`) while editor is focused
      //    must NEVER teleport the caret away from the end of the file!
      final caretBeforeSectionChange = textCtrl.selection.baseOffset;
      expect(caretBeforeSectionChange, greaterThan(baseLen));
      if (controller.lens.melodicSequences.length >= 2) {
        controller.selectMelodicSequence(1, focusScript: false);
        await tester.pump();
        expect(
          textCtrl.selection.baseOffset,
          equals(caretBeforeSectionChange),
          reason:
              'Background playback section follow must never yank focused editor caret',
        );
      }

      // 3. Editing `bpm: 128` -> `bpm: 148` in code pushes live BPM to WebAudio immediately.
      audio.bpmUpdates.clear();
      final editedBpm = textCtrl.text.replaceFirst('bpm: 128', 'bpm: 148');
      await tester.enterText(fieldFinder, editedBpm);
      await tester.pump(_postDebounceWait);
      expect(controller.bpm, closeTo(148.0, 0.01));
      expect(audio.bpmUpdates, contains(148.0));
    },
  );

  test(
    'ClipCardSurfaceColors keeps warm amber/legacy brown hues vibrant and high-contrast on dark themes',
    () {
      const darkTheme = StudioThemeData.nordicObsidian;
      for (final rawColor in const <Color>[
        Color(0xFFD49B54),
        Color(0xFFF59E0B),
        Color(0xFFFF8A5B),
        Color(0xFF22D3EE),
        Color(0xFFA78BFA),
      ]) {
        final resolved = ClipCardSurfaceColors.resolve(
          rawColor,
          isLightMode: false,
          isMuted: false,
          theme: darkTheme,
        );
        final headerHsl = HSLColor.fromColor(resolved.headerFill);
        expect(
          headerHsl.saturation,
          greaterThanOrEqualTo(0.68),
          reason: 'Clip header must stay vivid and never wash out into mud',
        );
        expect(
          headerHsl.lightness,
          greaterThanOrEqualTo(0.56),
          reason: 'Dark-mode clip header must stay luminous, never dark brown',
        );
        final noteHsl = HSLColor.fromColor(resolved.noteAccent);
        expect(noteHsl.lightness, greaterThanOrEqualTo(0.64));
        // Verify dark/light header ink maintains WCAG AA/AAA contrast >= 4.5:1.
        final l1 = resolved.headerFill.computeLuminance();
        final l2 = resolved.headerText.computeLuminance();
        final contrast =
            (l1 > l2 ? (l1 + 0.05) / (l2 + 0.05) : (l2 + 0.05) / (l1 + 0.05));
        expect(contrast, greaterThanOrEqualTo(4.5));
      }
    },
  );
}
