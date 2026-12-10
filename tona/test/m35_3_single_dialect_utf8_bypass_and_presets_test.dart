import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/live_view_model.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/live_arranger/live_syntax_parser.dart';

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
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
}

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m35_3_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final bridge = TonaRustBridge.open(storageDirPath: dir.path);
  expect(
    bridge.isNativeFfiBound,
    isTrue,
    reason: 'M35.3 tests require real native FFI (TONALANG_LIB_PATH)',
  );
  return bridge;
}

void _assertZeroErrorsAndSingleDialect(
  TonaStudioController controller,
  String source, {
  required String contextLabel,
  bool allowMissingPluginWarning = false,
}) {
  expect(
    source.contains('resonance:'),
    isFalse,
    reason: '$contextLabel emitted removed parameter spelling resonance:',
  );
  expect(
    source.contains('.bar'),
    isFalse,
    reason: '$contextLabel emitted dot-qualified .bar/.bars unit',
  );
  expect(
    source.contains('.beat'),
    isFalse,
    reason: '$contextLabel emitted dot-qualified .beat/.beats unit',
  );
  expect(
    source.contains('#909'),
    isFalse,
    reason: '$contextLabel emitted brand kit tag #909',
  );
  controller.loadScript(source, quantized: false);
  final errors =
      controller.lens.diagnostics
          .where((d) => d.severity.toUpperCase().contains('ERROR'))
          .toList();
  expect(
    errors,
    isEmpty,
    reason:
        '$contextLabel failed Tona compilation with diagnostics: '
        '${errors.map((e) => e.message).join(' | ')}\nSource:\n$source',
  );
  final unexpected =
      controller.lens.diagnostics
          .where(
            (d) =>
                !(allowMissingPluginWarning &&
                    d.severity.toUpperCase().contains('WARN') &&
                    d.message.contains('W011:')),
          )
          .toList();
  expect(
    unexpected,
    isEmpty,
    reason:
        '$contextLabel produced unexpected diagnostics: '
        '${unexpected.map((e) => '${e.severity}: ${e.message}').join(' | ')}',
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M35.3 Single-Dialect Codegen, UTF-8 Bypass & Device Presets', () {
    test(
      '1. All built-in device presets, browser catalog presetCodes, lane templates, generator rewrites, and launch quantize tokens compile with 0 errors and zero legacy/brand tokens',
      () async {
        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('single_dialect'),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // (a) Verify brand-free metadata across presets, autocomplete, browser, and sample catalog
        final epPresets = getBuiltInDevicePresets('ElectricPiano');
        final tinePianoPresets = getBuiltInDevicePresets('TinePiano');
        final reedPianoPresets = getBuiltInDevicePresets('ReedPiano');
        expect(epPresets.length, equals(4));
        expect(tinePianoPresets.length, equals(4));
        expect(reedPianoPresets.length, equals(4));
        expect(
          tinePianoPresets.every((p) => p.deviceType == 'TinePiano'),
          isTrue,
        );
        expect(
          reedPianoPresets.every((p) => p.deviceType == 'ReedPiano'),
          isTrue,
        );
        expect(
          epPresets.map((p) => p.name),
          containsAll(<String>[
            'Warm Velvet',
            'Classic Bell',
            'Vintage Tine Bark',
            'Mellow Dream',
          ]),
        );
        expect(epPresets.any((p) => p.name.contains('Stage 73')), isFalse);

        for (final item in defaultBrowserCatalog) {
          for (final tag in item.tags) {
            expect(tag, isNot(equals('808')), reason: 'Item ${item.id} tag');
            expect(tag, isNot(equals('909')), reason: 'Item ${item.id} tag');
            expect(tag, isNot(equals('tb303')), reason: 'Item ${item.id} tag');
            expect(
              tag.toLowerCase(),
              isNot(contains('rhodes')),
              reason: 'Item ${item.id} tag must be brand-free',
            );
          }
          expect(item.id.toLowerCase(), isNot(contains('rhodes')));
          expect(item.name.toLowerCase(), isNot(contains('rhodes')));
          expect(item.description.toLowerCase(), isNot(contains('rhodes')));
        }
        for (final sample in StudioSampleCatalogEntry.defaultCatalog) {
          expect(sample.title.toLowerCase(), isNot(contains('rhodes')));
        }
        const removedParamSpellings = <String>{
          'cut',
          'resonance',
          'dec',
          'att',
          'sus',
          'rel',
          'vol',
          'volume',
          'level',
          'amp',
          'duration',
          'length',
          'len',
          'backend',
          'retune',
          'palette',
          'formant_shift',
        };
        final staticPool =
            TonaStudioControllerDelegates.computeInstantCompletions('', 0);
        final dynamicPool =
            TonaStudioControllerDelegates.computeInstantCompletions(
              '',
              0,
              modules: controller.moduleCatalog,
            );
        controller.refreshCompletions(0);
        for (final (poolName, pool) in <(String, List<TouchCompletionItem>)>[
          ('staticCompletions', staticPool),
          ('dynamicCompletions', dynamicPool),
          ('touchCompletions', controller.completions),
        ]) {
          expect(
            pool.any((c) => c.label == 'res' && c.kind == 'parameter'),
            isTrue,
            reason: '$poolName must contain canonical parameter label res',
          );
          for (final comp in pool) {
            expect(comp.detail, isNot(contains('909')));
            final normalizedLabel =
                (comp.label.endsWith(':')
                        ? comp.label.substring(0, comp.label.length - 1)
                        : comp.label)
                    .trim()
                    .toLowerCase();
            if (comp.kind == 'parameter' || normalizedLabel == 'resonance') {
              expect(
                removedParamSpellings.contains(normalizedLabel),
                isFalse,
                reason:
                    '$poolName leaked RemovedSpelling parameter "${comp.label}" (${comp.kind})',
              );
            }
          }
        }

        // (b) Compile every getBuiltInDevicePresets entry across all 6 families
        const presetHosts = <(String, String Function(String args))>[
          ('ElectricPiano', _wrapTinePianoPreset),
          ('TinePiano', _wrapTinePianoPreset),
          ('ReedPiano', _wrapReedPianoPreset),
          ('Reverb', _wrapReverbPreset),
          ('LadderFilter', _wrapLpfPreset),
          ('Delay', _wrapDelayPreset),
          ('PolySynth', _wrapPolySynthPreset),
          ('Chorus', _wrapChorusPreset),
        ];
        for (final (family, buildScript) in presetHosts) {
          final presets = getBuiltInDevicePresets(family);
          expect(
            presets,
            isNotEmpty,
            reason: 'Family $family must have presets',
          );
          for (final preset in presets) {
            expect(preset.args.contains('resonance:'), isFalse);
            final script = buildScript(preset.args);
            _assertZeroErrorsAndSingleDialect(
              controller,
              script,
              contextLabel: 'DevicePreset($family :: ${preset.name})',
            );
          }
        }

        // (c) Compile every defaultBrowserCatalog presetCode
        final presetItems =
            defaultBrowserCatalog
                .where((b) => b.presetCode != null && b.presetCode!.isNotEmpty)
                .toList();
        expect(presetItems.length, greaterThanOrEqualTo(8));
        for (final item in presetItems) {
          _assertZeroErrorsAndSingleDialect(
            controller,
            item.presetCode!,
            contextLabel: 'BrowserItem(${item.id})',
          );
        }

        // (d) Spawn lanes for Clap, Vst3, Drum, and PolySynth and compile each lane source
        const laneSpecs = <(String, String)>[
          ('clap_lane', 'Clap'),
          ('vst3_lane', 'Vst3'),
          ('drum_lane', 'Drum'),
          ('poly_lane', 'PolySynth'),
        ];
        final offlineBridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_absent.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        addTearDown(offlineBridge.dispose);
        final fallbackLaneCtrl = TonaStudioController(
          bridge: offlineBridge,
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(fallbackLaneCtrl.dispose);

        for (final (trackName, modType) in laneSpecs) {
          controller.arranger.insertClipBlock(
            ArrangementClipBlock(
              clipId: 'clip_${trackName}_test',
              trackId: trackName,
              startBeat: 4.0,
              lengthBeats: 8.0,
              loopLengthBeats: 8.0,
              label: trackName,
            ),
          );
          controller.spawnInstrument(varName: trackName, moduleType: modType);
          final laneSrc = controller.trackFileSource('tracks/$trackName.tona');
          expect(laneSrc.trim(), isNotEmpty);
          if (modType == 'Drum') {
            expect(laneSrc, matches(RegExp(r'Drum\(\s*#kick')));
          }
          expect(laneSrc, isNot(contains('1..5 #intro')));
          final isExternalPluginLane = modType == 'Clap' || modType == 'Vst3';
          _assertZeroErrorsAndSingleDialect(
            controller,
            laneSrc,
            contextLabel: 'NativeProjectedLane($trackName, $modType)',
            allowMissingPluginWarning: isExternalPluginLane,
          );

          fallbackLaneCtrl.arranger.insertClipBlock(
            ArrangementClipBlock(
              clipId: 'clip_${trackName}_fallback',
              trackId: trackName,
              startBeat: 4.0,
              lengthBeats: 8.0,
              loopLengthBeats: 8.0,
              label: trackName,
            ),
          );
          fallbackLaneCtrl.spawnInstrument(
            varName: trackName,
            moduleType: modType,
          );
          final defaultLaneSrc = fallbackLaneCtrl.trackFileSource(
            'tracks/$trackName.tona',
          );
          expect(defaultLaneSrc.trim(), isNotEmpty);
          expect(defaultLaneSrc, isNot(contains('// $trackName:')));
          expect(defaultLaneSrc, isNot(contains('1..5 #intro')));
          expect(defaultLaneSrc, isNot(contains('#intro 4bars {')));
          expect(defaultLaneSrc, isNot(contains('song {')));
          final expectedDeclPrefix = switch (modType) {
            'Clap' => '$trackName = Clap("TonaRack.clap",',
            'Vst3' => '$trackName = Vst3("TonaRack.vst3",',
            'Drum' => '$trackName = Drum(#kick)',
            _ => '$trackName = $modType()',
          };
          expect(defaultLaneSrc.trim(), startsWith(expectedDeclPrefix));
          _assertZeroErrorsAndSingleDialect(
            controller,
            defaultLaneSrc,
            contextLabel: '_buildDefaultLaneSource($trackName, $modType)',
            allowMissingPluginWarning: isExternalPluginLane,
          );
        }

        // (e) Rust SSOT swap_track_generator normalizes resonance -> res
        const legacyResSource =
            'bpm: 124\n'
            'lead = PolySynth(waveform: #saw, cutoff: 1.4khz, resonance: 0.55).reverb(room: 0.4, mix: 0.2)\n'
            '#intro 4bars {\n'
            '  lead[C4 E4 G4 B4]\n'
            '}\n'
            'song {\n'
            '  1..5 #intro\n'
            '}\n';
        controller.loadScript(legacyResSource, quantized: false);
        controller.detailEditor.dispatchCommand(<String, dynamic>{
          'cmd': 'bake_punch_in_fx',
          'target_id': 'lead',
          'fx_method': 'swap_track_generator',
          'args_code': 'FM Synth',
        });
        final rewrittenFm = controller.sourceCode;
        expect(
          rewrittenFm,
          contains(
            'Fm(\n'
            '    algo: 3,\n'
            '    index: 2,\n'
            '    cutoff: 1.4khz,\n'
            '    res: 0.55,\n'
            ')',
          ),
        );
        _assertZeroErrorsAndSingleDialect(
          controller,
          rewrittenFm,
          contextLabel: 'swap_track_generator(Fm)',
        );

        controller.loadScript(legacyResSource, quantized: false);
        controller.detailEditor.dispatchCommand(<String, dynamic>{
          'cmd': 'bake_punch_in_fx',
          'target_id': 'lead',
          'fx_method': 'swap_track_generator',
          'args_code': 'PolySynth',
        });
        final rewrittenPoly = controller.sourceCode;
        expect(
          rewrittenPoly,
          contains('PolySynth(waveform: #saw, cutoff: 1.4khz, res: 0.55)'),
        );
        _assertZeroErrorsAndSingleDialect(
          controller,
          rewrittenPoly,
          contextLabel: 'swap_track_generator(PolySynth)',
        );

        const drumInputSource =
            'bpm: 124\n'
            'kick = PolySynth(waveform: #sine)\n'
            '#intro 4bars {\n'
            '  kick[x _ x _]\n'
            '}\n'
            'song {\n'
            '  1..5 #intro\n'
            '}\n';
        controller.loadScript(drumInputSource, quantized: false);
        controller.detailEditor.dispatchCommand(<String, dynamic>{
          'cmd': 'bake_punch_in_fx',
          'target_id': 'kick',
          'fx_method': 'swap_track_generator',
          'args_code': 'Drum Machine',
        });
        final rewrittenDrum = controller.sourceCode;
        expect(rewrittenDrum, contains('Drum(#kick, punch: 0.85)'));
        _assertZeroErrorsAndSingleDialect(
          controller,
          rewrittenDrum,
          contextLabel: 'swap_track_generator(Drum)',
        );

        // (f) setQuantizeDivision & LiveSyntaxParser emit canonical dotless tokens while accepting legacy inputs
        final capturedEvents = <Map<String, Object?>>[];
        final testStore = StudioStore();
        final liveVm = LiveViewModel(
          store: testStore,
          dispatchIntent: (_, {ClientSeq? clientSeq}) => true,
          dispatchStudioEvent: (Map<String, Object?> ev) {
            capturedEvents.add(Map<String, Object?>.from(ev));
          },
          dispatchCommand: (_) {},
        );
        const expectedTokens = <(String, String, String, double)>[
          ('0', '0beats', '0beats', 0.0),
          ('0.beats', '0beats', '0beats', 0.0),
          ('1/16', '1/16', '0.25beats', 0.25),
          ('1/4', '1/4', '1beat', 1.0),
          ('1.bar', '1bar', '1bar', 4.0),
          ('1 bar', '1bar', '1bar', 4.0),
          ('2.bars', '2bars', '2bars', 8.0),
          ('4 bars', '4bars', '4bars', 16.0),
        ];
        for (final (inputDiv, expectedTok, expectedLiveDur, expectedBeats)
            in expectedTokens) {
          capturedEvents.clear();
          liveVm.setQuantizeDivision(inputDiv);
          expect(capturedEvents, hasLength(1));
          final tok = capturedEvents.single['quantization'] as String;
          expect(tok, equals(expectedTok));
          expect(tok.contains('.'), isFalse);
          expect(
            capturedEvents.single['quantize_beats'],
            equals(expectedBeats),
          );
          final liveScript =
              'bpm: 126\n'
              'lead = PolySynth(waveform: #saw)\n'
              '#intro 4bars {\n'
              '  lead[C4 E4 G4 B4]\n'
              '}\n'
              'live {\n'
              '  launch: $expectedLiveDur\n'
              '  #intro then stop\n'
              '}\n'
              'song {\n'
              '  1..5 #intro\n'
              '}\n';
          _assertZeroErrorsAndSingleDialect(
            controller,
            liveScript,
            contextLabel:
                'setQuantizeDivision($inputDiv -> $tok / $expectedLiveDur)',
          );
        }

        const defaultLiveParsed = ParsedLiveBlock();
        expect(defaultLiveParsed.launchQuantization, equals('1bar'));
        final parsedNoLaunch = LiveSyntaxParser.parse(
          'live {\n  #intro then #drop\n}\n',
        );
        expect(parsedNoLaunch.launchQuantization, equals('1bar'));
        expect(parsedNoLaunch.quantizedBeats, equals(4.0));
        expect(
          LiveSyntaxParser.parse(
            'live {\n  launch: 0beats\n}\n',
          ).quantizedBeats,
          equals(0.0),
        );
        expect(
          LiveSyntaxParser.parse('live {\n  launch: 2bars\n}\n').quantizedBeats,
          equals(8.0),
        );
      },
    );

    test(
      '2. Toggling FX bypass ON then OFF on a script prefixed with multi-byte UTF-8 preserves every character and compiles with 0 diagnostics',
      () async {
        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('utf8_bypass'),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        const utf8Header = '// 🎹 Café — warm lead\n';
        const utf8Script =
            '$utf8Header'
            'bpm: 124\n'
            'lead = PolySynth(waveform: #saw, cutoff: 1.4khz, res: 0.35).lpf(cutoff: 900hz, res: 0.4).reverb(room: 0.6, mix: 0.28)\n'
            '#intro 4bars {\n'
            '  lead[C4 E4 G4 B4]\n'
            '}\n'
            'song {\n'
            '  1..5 #intro\n'
            '}\n';

        controller.loadScript(utf8Script, quantized: false);
        expect(controller.lens.diagnostics, isEmpty);

        final initialDevices =
            controller.store.devicesSlice!.trackDevices.first.devices;
        expect(initialDevices.length, equals(3));
        expect(initialDevices[0].deviceType, equals('PolySynth'));
        final lpfId = initialDevices[1].id;
        expect(initialDevices[1].bypassed, isFalse);

        // Toggle bypass ON
        controller.postIntent(
          StudioIntentToggleDeviceBypass(
            trackId: const TrackId(1),
            deviceId: lpfId,
          ),
        );
        expect(controller.sourceCode.startsWith(utf8Header), isTrue);
        expect(
          controller.sourceCode,
          contains('.lpf(cutoff: 900hz, res: 0.4, bypass: true)'),
        );
        expect(
          controller.sourceCode,
          contains('.reverb(room: 0.6, mix: 0.28)'),
        );
        expect(controller.lens.diagnostics, isEmpty);
        expect(
          controller.store.devicesSlice!.trackDevices.first.devices
              .firstWhere((d) => d.id == lpfId)
              .bypassed,
          isTrue,
        );

        // Toggle bypass OFF (un-bypass) -> must slice UTF-8 bytes cleanly without corrupting multi-byte prefix or trailing FX
        controller.postIntent(
          StudioIntentToggleDeviceBypass(
            trackId: const TrackId(1),
            deviceId: lpfId,
          ),
        );
        expect(controller.sourceCode.startsWith(utf8Header), isTrue);
        expect(
          controller.sourceCode,
          contains(
            'lead = PolySynth(waveform: #saw, cutoff: 1.4khz, res: 0.35)',
          ),
        );
        expect(
          controller.sourceCode,
          contains('.lpf(cutoff: 900hz, res: 0.4)'),
        );
        expect(
          controller.sourceCode,
          contains('.reverb(room: 0.6, mix: 0.28)'),
        );
        expect(controller.sourceCode, isNot(contains('bypass')));
        expect(controller.lens.diagnostics, isEmpty);
        expect(
          controller.store.devicesSlice!.trackDevices.first.devices
              .firstWhere((d) => d.id == lpfId)
              .bypassed,
          isFalse,
        );
      },
    );

    testWidgets(
      '3. Tapping btn_device_presets_<id> on mounted HardwareDeviceRackStrip opens DevicePresetBrowserDialog and applies Liquid Sweep (res: 0.7) with 0 diagnostics',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1440, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('rack_presets'),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        const initialScript =
            '// 🎹 Café — filter rack\n'
            'bpm: 126\n'
            'lead = PolySynth(waveform: #saw, cutoff: 1.5khz, res: 0.25).lpf(cutoff: 800hz, res: 0.20).reverb(room: 0.5, mix: 0.25)\n'
            '#intro 4bars {\n'
            '  lead[C4 Eb4 G4 Bb4]\n'
            '}\n'
            'song {\n'
            '  1..5 #intro\n'
            '}\n';
        controller.loadScript(initialScript, quantized: false);
        controller.selectTrackByIndex(0);
        expect(controller.lens.diagnostics, isEmpty);

        final devices =
            controller.store.devicesSlice!.trackDevices.first.devices;
        final lpfDevice = devices[1];
        expect(lpfDevice.slotIndex, equals(1));

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final presetBtnFinder = find.byKey(
          Key('btn_device_presets_${lpfDevice.id.value}'),
        );
        expect(presetBtnFinder, findsOneWidget);

        // Verify monochrome-at-rest icon color
        final presetIcon = tester.widget<TonaSvgIcon>(
          find.descendant(
            of: presetBtnFinder,
            matching: find.byType(TonaSvgIcon),
          ),
        );
        expect(presetIcon.icon, equals(TonaIcon.folderPresets));
        expect(
          presetIcon.color,
          equals(StudioThemeData.nordicObsidian.secondaryText),
        );

        // Tap header preset button -> opens DevicePresetBrowserDialog
        await tester.tap(presetBtnFinder);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('device_preset_browser_dialog')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('preset_item_Liquid Sweep')),
          findsOneWidget,
        );

        // Select 'Liquid Sweep' (cutoff: 2.4khz, res: 0.7)
        await tester.tap(find.byKey(const Key('preset_item_Liquid Sweep')));
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('device_preset_browser_dialog')),
          findsNothing,
        );
        expect(
          controller.sourceCode.startsWith('// 🎹 Café — filter rack\n'),
          isTrue,
        );
        expect(
          controller.sourceCode,
          contains('.lpf(cutoff: 2.4khz, res: 0.7)'),
        );
        expect(controller.sourceCode, isNot(contains('resonance:')));
        expect(controller.lens.diagnostics, isEmpty);
        expect(tester.takeException(), isNull);
      },
    );
  });
}

String _wrapTinePianoPreset(String args) =>
    'bpm: 96\nkeys = TinePiano($args)\n#intro 4bars {\n  keys[C3 E3 G3 B3]\n}\nsong {\n    #intro\n}\n';

String _wrapReedPianoPreset(String args) =>
    'bpm: 96\nkeys = ReedPiano($args)\n#intro 4bars {\n  keys[C3 E3 G3 B3]\n}\nsong {\n    #intro\n}\n';

String _wrapReverbPreset(String args) =>
    'bpm: 120\nlead = PolySynth(waveform: #saw).reverb($args)\n#intro 4bars {\n  lead[C4 E4 G4 B4]\n}\nsong {\n    #intro\n}\n';

String _wrapLpfPreset(String args) =>
    'bpm: 128\nlead = PolySynth(waveform: #saw).lpf($args)\n#intro 4bars {\n  lead[C3 G3 C4 Eb4]\n}\nsong {\n    #intro\n}\n';

String _wrapDelayPreset(String args) =>
    'bpm: 124\nlead = PolySynth(waveform: #saw).delay($args)\n#intro 4bars {\n  lead[C4 _ E4 _]\n}\nsong {\n    #intro\n}\n';

String _wrapPolySynthPreset(String args) =>
    'bpm: 128\nlead = PolySynth($args)\n#intro 4bars {\n  lead[C4 E4 G4 B4]\n}\nsong {\n    #intro\n}\n';

String _wrapChorusPreset(String args) =>
    'bpm: 122\nlead = PolySynth(waveform: #saw).chorus($args)\n#intro 4bars {\n  lead[C4 E4 G4 B4]\n}\nsong {\n    #intro\n}\n';
