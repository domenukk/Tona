import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';
import 'package:tona/src/features/editor/autocomplete_trigger.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

class _RecordingWebAudioDriver extends WebAudioDriver {
  final List<(String, String, double)> nodeParams =
      <(String, String, double)>[];
  final List<String> loadedScripts = <String>[];
  final List<String> eventsOrder = <String>[];
  final List<(String, double)> drumTriggers = <(String, double)>[];
  final List<(String, String, double, double)> synthTriggers =
      <(String, String, double, double)>[];
  final List<(String, String, double, double)> previewInstrumentCalls =
      <(String, String, double, double)>[];

  @override
  void init() {}

  @override
  void loadScript(String sourceCode) {
    loadedScripts.add(sourceCode);
    eventsOrder.add('loadScript:$sourceCode');
  }

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    nodeParams.add((nodeName, paramName, value));
  }

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    synthTriggers.add((noteName, waveform, durationSec, velocity));
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    drumTriggers.add((drumType, velocity));
  }

  @override
  void previewInstrument(
    String slug, {
    String note = 'C4',
    double velocity = 0.85,
    double durationSec = 0.5,
  }) {
    previewInstrumentCalls.add((slug, note, velocity, durationSec));
  }

  @override
  void setPlaying(bool playing, double bpm) {
    eventsOrder.add('setPlaying:$playing@$bpm');
  }

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

const Key _popupKey = Key('code_editor_autocomplete_popup');

void _configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = const Size(1600, 900);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async {
    await loadRealTestFonts();
  });

  test(
    'M41.10b (1 & 2): Logarithmic remote SliderSlidieUpdatedBridgeEvent cutoff, human-unit banner, & <track>_src routing',
    () async {
      final driver = _RecordingWebAudioDriver();
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: driver,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      const fxChainedScript = '''
bpm: 124
chords = PolySynth(waveform: #saw, cutoff: 220hz, res: 0.3).reverb(mix: 0.25)
#main 2bars {
  chords [<C3 G3 C4 Eb4>:8]
}
song {
  #main
}
''';
      controller.loadScript(fxChainedScript, quantized: false);
      driver.nodeParams.clear();

      // 1. Midpoint normalized v = 0.5 MUST map logarithmically: 20 * 1000^0.5 ≈ 632.4555 Hz (never linear 10010 Hz!).
      controller.sendWsMessageForTesting(<String, dynamic>{
        'type': 'slider_slidie_updated',
        'peer_id': 'peer-b',
        'peer_name': 'Alice',
        'param_name': 'chords.cutoff',
        'value': 0.5,
      });
      final midCall = driver.nodeParams.lastWhere((e) => e.$2 == 'cutoff');
      expect(midCall.$1, equals('chords_src'));
      expect(midCall.$3, closeTo(632.4555, 1.0));
      expect(controller.lastStatusBanner, contains('632 Hz'));

      // 2. Top normalized v = 1.0 maps to 20.0 kHz with clean human unit banner (`20.0 kHz`, never `1.0`).
      controller.sendWsMessageForTesting(<String, dynamic>{
        'type': 'slider_slidie_updated',
        'peer_id': 'peer-b',
        'peer_name': 'Alice',
        'param_name': 'chords.cutoff',
        'value': 1.0,
      });
      final topCall = driver.nodeParams.lastWhere((e) => e.$2 == 'cutoff');
      expect(topCall.$1, equals('chords_src'));
      expect(topCall.$3, closeTo(20000.0, 0.5));
      expect(controller.lastStatusBanner, contains('20.0 kHz'));
      expect(controller.lastStatusBanner, isNot(contains('= 1.0')));
    },
  );

  testWidgets(
    'M41.10b (3): LeftCollapsibleBrowser previews un-spawned items with distinct slugs & spawns #clap / #hat_closed',
    (WidgetTester tester) async {
      _configureDesktopViewport(tester);
      final tmpStorage = Directory.systemTemp.createTempSync(
        'm41_10b_browser_',
      );
      addTearDown(() {
        if (tmpStorage.existsSync()) {
          tmpStorage.deleteSync(recursive: true);
        }
      });
      final driver = _RecordingWebAudioDriver();
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(storageDirPath: tmpStorage.path),
        webAudioDriver: driver,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Row(
              children: <Widget>[
                LeftCollapsibleBrowser(controller: controller),
              ],
            ),
          ),
        ),
      );
      await tester.pump();

      // Audition built-in Acid Bass, Sub Bass, Studio Drum Kit, and Tine Piano.
      driver.drumTriggers.clear();
      driver.synthTriggers.clear();

      const clapSynthItem = BrowserItem(
        id: 'clap_synth',
        name: 'Clap Synth',
        tab: BrowserTab.instruments,
        category: 'Drums',
        description: 'Analog handclap synthesizer',
        moduleType: 'ClapSynth',
        trackType: 'drums',
      );
      const hiHatSynthItem = BrowserItem(
        id: 'hihat_synth',
        name: 'Hi-Hat Synth',
        tab: BrowserTab.instruments,
        category: 'Drums',
        description: 'Metallic 6-oscillator hi-hat synthesizer',
        moduleType: 'HiHatSynth',
        trackType: 'drums',
      );
      final acidBassItem = defaultBrowserCatalog.firstWhere(
        (i) => i.id == 'acid_bass',
      );
      final subBassItem = defaultBrowserCatalog.firstWhere(
        (i) => i.id == 'sub_bass',
      );

      expect(resolveBrowserPreviewInstrumentSlug(clapSynthItem), 'clapsynth');
      expect(resolveBrowserPreviewInstrumentSlug(hiHatSynthItem), 'hihatsynth');
      expect(resolveBrowserPreviewInstrumentSlug(acidBassItem), 'acid_bass');
      expect(resolveBrowserPreviewInstrumentSlug(subBassItem), 'sub_bass');

      // Verify un-spawned browser drum/synth items route to previewInstrument!
      driver.drumTriggers.clear();
      driver.synthTriggers.clear();
      driver.previewInstrumentCalls.clear();

      controller.previewBrowserInstrument(
        resolveBrowserPreviewInstrumentSlug(clapSynthItem),
        noteName: 'Eb1',
      );
      controller.previewBrowserInstrument(
        resolveBrowserPreviewInstrumentSlug(hiHatSynthItem),
        noteName: 'F#1',
      );
      await tester.tap(
        find.byKey(const Key('browser_audition_button_acid_bass')),
      );
      await tester.pump();
      expect(
        driver.previewInstrumentCalls.map((e) => (e.$1, e.$2)),
        containsAll(<(String, String)>[
          ('clapsynth', 'Eb1'),
          ('hihatsynth', 'F#1'),
          ('acid_bass', 'C2'),
        ]),
      );

      // Verify BrowserDrumVoiceSpec excludes DrumRack items while mapping single-voice drum synths.
      final studioDrumKitItem = defaultBrowserCatalog.firstWhere(
        (i) => i.id == 'studio_drum_kit',
      );
      final subDrumCoreItem = defaultBrowserCatalog.firstWhere(
        (i) => i.id == 'drum_sub_core',
      );
      expect(BrowserDrumVoiceSpec.matchItem(studioDrumKitItem), isNull);
      expect(BrowserDrumVoiceSpec.matchItem(subDrumCoreItem), isNull);
      expect(
        BrowserDrumVoiceSpec.matchItem(clapSynthItem),
        BrowserDrumVoiceSpec.clap,
      );
      expect(
        BrowserDrumVoiceSpec.matchItem(hiHatSynthItem),
        BrowserDrumVoiceSpec.hatClosed,
      );

      // 1. Studio Drum Kit & Sub Drum Core spawn multi-pad `DrumRack()` in 1 atomic Undo step,
      //    and multi-pad DrumRack track routes pad notes (`D#2`) to playSynthNote (preserving pitch)!
      final kitAddBtn = find.byKey(
        const Key('browser_add_button_studio_drum_kit'),
      );
      await tester.ensureVisible(kitAddBtn);
      await tester.tap(kitAddBtn);
      await tester.pump(const Duration(milliseconds: 50));
      expect(controller.sourceCode, contains('studio_drum_kit = DrumRack()'));
      expect(controller.sourceCode, isNot(contains('snare_2')));
      driver.synthTriggers.clear();
      controller.auditionNote(noteName: 'D#2', instrumentId: 'studio_drum_kit');
      expect(
        driver.synthTriggers.any(
          (e) => e.$1 == 'D#2' && e.$2 == 'studio_drum_kit',
        ),
        isTrue,
      );
      controller.undoLastOperation();
      await tester.pump();
      expect(controller.sourceCode, isNot(contains('studio_drum_kit')));

      await tester.enterText(
        find.byKey(LeftCollapsibleBrowserKeys.searchField),
        'Sub Drum Core',
      );
      await tester.pump();
      final subCoreAddBtn = find.byKey(
        const Key('browser_add_button_drum_sub_core'),
      );
      expect(subCoreAddBtn, findsOneWidget);
      await tester.tap(subCoreAddBtn);
      await tester.pump(const Duration(milliseconds: 50));
      expect(controller.sourceCode, contains('sub_drum_core = DrumRack()'));
      controller.undoLastOperation();
      await tester.pump();
      expect(controller.sourceCode, isNot(contains('sub_drum_core')));

      // 2. Clap Synth spawns `clap_2 = Drum(#clap)` in 1 atomic step; 1 Undo removes `clap_2` completely!
      await tester.enterText(
        find.byKey(LeftCollapsibleBrowserKeys.searchField),
        'Clap Synth',
      );
      await tester.pump();
      final clapAddBtn = find.byKey(
        const Key('browser_add_button_mod_clapsynth'),
      );
      expect(clapAddBtn, findsOneWidget);
      await tester.tap(clapAddBtn);
      await tester.pump(const Duration(milliseconds: 50));
      expect(controller.sourceCode, contains('clap_2 = Drum(#clap)'));
      expect(controller.sourceCode, isNot(contains('clap_2 = Drum(#kick)')));
      controller.undoLastOperation();
      await tester.pump();
      expect(controller.sourceCode, isNot(contains('clap_2')));

      // 3. Hi-Hat Synth spawns `hat_2 = Drum(#hat_closed)` in 1 atomic step; 1 Undo removes `hat_2`!
      await tester.enterText(
        find.byKey(LeftCollapsibleBrowserKeys.searchField),
        'Hi-Hat Synth',
      );
      await tester.pump();
      final hatAddBtn = find.byKey(
        const Key('browser_add_button_mod_hihatsynth'),
      );
      expect(hatAddBtn, findsOneWidget);
      await tester.tap(hatAddBtn);
      await tester.pump(const Duration(milliseconds: 50));
      expect(controller.sourceCode, contains('hat_2 = Drum(#hat_closed)'));
      expect(controller.sourceCode, isNot(contains('hat_2 = Drum(#kick)')));
      controller.undoLastOperation();
      await tester.pump();
      expect(controller.sourceCode, isNot(contains('hat_2')));
      await tester.pump(const Duration(milliseconds: 400));
    },
  );

  testWidgets(
    'M41.10b (4B & 6): <180ms Play flushes pending editor buffer; numeric literals dismiss completion; { + } skips duplicate }',
    (WidgetTester tester) async {
      _configureDesktopViewport(tester);
      final tmpStorage = Directory.systemTemp.createTempSync(
        'm41_10b_browser_',
      );
      addTearDown(() {
        if (tmpStorage.existsSync()) {
          tmpStorage.deleteSync(recursive: true);
        }
      });
      final driver = _RecordingWebAudioDriver();
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(storageDirPath: tmpStorage.path),
        webAudioDriver: driver,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 50));

      // Pure unit verification of AutocompleteTrigger numeric & unit dismissal (zero RegExp).
      expect(AutocompleteTrigger.shouldOpen('bpm: 122', 8), isFalse);
      expect(AutocompleteTrigger.shouldOpen('cutoff: 800hz', 13), isFalse);
      expect(AutocompleteTrigger.shouldOpen('gain: -6db', 10), isFalse);
      expect(AutocompleteTrigger.shouldOpen('mix: 0.5', 8), isFalse);
      expect(AutocompleteTrigger.shouldOpen('len = 4bars', 11), isFalse);
      expect(AutocompleteTrigger.shouldOpen('lead = Po', 9), isTrue);

      final editorFinder = find.byKey(AppConstants.codeEditorTextFieldKey);
      expect(editorFinder, findsOneWidget);
      await tester.tap(editorFinder);
      await tester.pump();

      // Set baseline `bpm: 130`, then type single-character incremental edit `bpm: 138`
      // so the 180 ms `_compileDebounceTimer` is armed and `_pendingDebouncedCode` is still pending!
      controller.loadScript('bpm: 130', quantized: false);
      await tester.pump();
      await tester.tap(editorFinder);
      await tester.pump();

      await tester.enterText(editorFinder, 'bpm: 138');
      await tester.pump(const Duration(milliseconds: 20));
      expect(find.byKey(_popupKey), findsNothing);
      expect(controller.sourceCode, equals('bpm: 130'));

      // 4B: Within 20 ms (< 180 ms debounce window!), invoke `controller.play()` and verify
      // `bpm: 138` is flushed synchronously BEFORE `setPlaying(true, ...)`!
      driver.eventsOrder.clear();
      controller.play();
      expect(controller.sourceCode, contains('bpm: 138'));
      final loadIdx = driver.eventsOrder.indexWhere(
        (e) => e.startsWith('loadScript:') && e.contains('bpm: 138'),
      );
      final playIdx = driver.eventsOrder.indexWhere(
        (e) => e.startsWith('setPlaying:true'),
      );
      expect(loadIdx, greaterThanOrEqualTo(0));
      expect(playIdx, greaterThan(loadIdx));
      controller.pause();
      await tester.pump();

      // Press Enter after `bpm: 138` -> must insert a newline, NOT `bpm` or `PolySynth`!
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      final tfAfterEnter = tester.widget<TextField>(editorFinder);
      expect(tfAfterEnter.controller!.text, equals('bpm: 138\n'));

      // 6B: Type `#a 1bar ` then `{` then `}` -> must auto-pair `{}` and overtype-skip `}` (zero `}}`)!
      await tester.enterText(editorFinder, 'bpm: 138\n#a 1bar ');
      await tester.pump();
      final textBeforeBrace =
          tester.widget<TextField>(editorFinder).controller!;
      textBeforeBrace.selection = TextSelection.collapsed(
        offset: textBeforeBrace.text.length,
      );
      await tester.enterText(editorFinder, 'bpm: 138\n#a 1bar {');
      await tester.pump();
      expect(textBeforeBrace.text, equals('bpm: 138\n#a 1bar {}'));
      expect(
        textBeforeBrace.selection.baseOffset,
        equals('bpm: 138\n#a 1bar {'.length),
      );

      // Now type closing `}` right before the auto-paired `}` via TextInputFormatter delta!
      final withClosingTyped = textBeforeBrace.text.replaceRange(
        textBeforeBrace.selection.baseOffset,
        textBeforeBrace.selection.baseOffset,
        '}',
      );
      tester.testTextInput.updateEditingValue(
        TextEditingValue(
          text: withClosingTyped,
          selection: TextSelection.collapsed(
            offset: textBeforeBrace.selection.baseOffset + 1,
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 200));
      expect(textBeforeBrace.text, equals('bpm: 138\n#a 1bar {}'));
      expect(textBeforeBrace.text.contains('}}'), isFalse);
      expect(
        textBeforeBrace.selection.baseOffset,
        equals('bpm: 138\n#a 1bar {}'.length),
      );
    },
  );

  testWidgets(
    'M41.10b (5c & 5d): AgentBridgeResponseParser surfaces resp["code"], solo controllers use unique session_id, & AiCoProducerDrawer auto-scrolls',
    (WidgetTester tester) async {
      _configureDesktopViewport(tester);
      final driverA = _RecordingWebAudioDriver();
      final driverB = _RecordingWebAudioDriver();
      final ctrlA = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: driverA,
        initialIsPlaying: false,
      );
      final ctrlB = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: driverB,
        initialIsPlaying: false,
      );
      addTearDown(ctrlA.dispose);
      addTearDown(ctrlB.dispose);
      await ctrlA.initialize(startTelemetryLoop: false, restoreFromDisk: false);
      await ctrlB.initialize(startTelemetryLoop: false, restoreFromDisk: false);

      // 5d: Two solo controllers must generate distinct non-default `session_id`s and include them on requests!
      expect(ctrlA.effectiveAgentSessionId, isNotEmpty);
      expect(ctrlB.effectiveAgentSessionId, isNotEmpty);
      expect(ctrlA.effectiveAgentSessionId, isNot(equals('default00001')));
      expect(ctrlA.effectiveAgentSessionId, isNot(equals('local')));
      expect(
        ctrlA.effectiveAgentSessionId,
        isNot(equals(ctrlB.effectiveAgentSessionId)),
      );

      Map<String, dynamic>? capturedReqA;
      final prevCode = ctrlA.sourceCode;
      const updatedCode = '''
bpm: 130
lead = PolySynth(waveform: #saw, cutoff: 2600hz)
#drop 2bars {
  lead [C4 Eb4 G4 Bb4]
}
song {
  #drop
}
''';

      // 5c: `resp` omits `proposed_code` & `proposed_patches`, returning updated `.vs` in `resp['code']`!
      final parsed = AgentBridgeResponseParser.parse(
        <String, dynamic>{
          'status': 'ok',
          'summary': 'Added C minor 7th lead riff at 130 BPM.',
          'code': updatedCode,
        },
        prompt: 'Add a lead riff',
        fallbackMode: AgentTaskMode.compose,
        currentSourceCode: prevCode,
      );
      expect(parsed.turn.isError, isFalse);
      expect(parsed.turn.proposedCode, equals(updatedCode));
      expect(parsed.proposedPatches, hasLength(1));
      expect(
        parsed.proposedPatches.single.formattedSource,
        equals(updatedCode),
      );

      // Populate several prior turns so the chat ListView exceeds viewport height, then mount AiCoProducerDrawer
      // and submit a new turn returning `code` — verifying both `session_id` and automatic scroll to `ProposedAgentDiffCard`!
      for (int i = 0; i < 8; i++) {
        await ctrlA.submitAgentPromptVerified(
          'Warmup prompt $i',
          transportOverride:
              (Map<String, dynamic> req) async => <String, dynamic>{
                'status': 'agent_reply',
                'reply':
                    'Completed musical adjustment step $i with detailed eq/reverb balance notes across bars 1..8.',
              },
        );
      }

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 380,
              height: 300,
              child: AiCoProducerDrawer(controller: ctrlA),
            ),
          ),
        ),
      );
      await tester.pump();

      final longExplanation = List<String>.generate(
        18,
        (int idx) =>
            'Step ${idx + 1}: Sculpted C minor 7th sawtooth lead filter envelope, harmonic voicing, and stereo room decay.',
      ).join('\n');

      await ctrlA.submitAgentPromptVerified(
        'Write a C minor 7th lead drop',
        transportOverride: (Map<String, dynamic> req) async {
          capturedReqA = req;
          return <String, dynamic>{
            'status': 'ok',
            'summary': longExplanation,
            'code': updatedCode,
          };
        },
      );
      for (int frame = 0; frame < 6; frame++) {
        await tester.pump(const Duration(milliseconds: 16));
      }

      expect(
        capturedReqA?['session_id'],
        equals(ctrlA.effectiveAgentSessionId),
      );
      expect(find.byType(ProposedAgentDiffCard), findsOneWidget);

      final scrollable = tester.state<ScrollableState>(
        find
            .descendant(
              of: find.byKey(const Key('co_producer_chat_list_view')),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      expect(scrollable.position.pixels, greaterThan(0.0));
      final listRect = tester.getRect(
        find.byKey(const Key('co_producer_chat_list_view')),
      );
      final cardRect = tester.getRect(find.byType(ProposedAgentDiffCard));
      expect(cardRect.bottom, lessThanOrEqualTo(listRect.bottom + 1.5));
    },
  );
}
