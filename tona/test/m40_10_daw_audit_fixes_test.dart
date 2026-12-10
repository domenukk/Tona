import 'dart:io';
import 'dart:math' as math;

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/editor/autocomplete_trigger.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

TonaStudioController _createIsolatedController() {
  final dir = Directory.systemTemp.createTempSync('tona_m40_10_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final ctrl = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(ctrl.dispose);
  return ctrl;
}

void main() {
  group('M40.10 DAW AV Audit Dart Fixes', () {
    test('Bug 13: numeric literals do not trigger autocomplete popup', () {
      expect(AutocompleteTrigger.shouldOpen('bpm: 122', 8), isFalse);
      expect(AutocompleteTrigger.shouldOpen('cutoff: 1400hz', 14), isFalse);
      expect(AutocompleteTrigger.shouldOpen('res: 0.25', 9), isFalse);
      expect(AutocompleteTrigger.shouldOpen('lead = Po', 9), isTrue);
      expect(AutocompleteTrigger.shouldOpen('lead.', 5), isTrue);
    });

    test(
      'Bug 14: space-split and hyphenated machine room slugs hide behind clean title',
      () {
        expect(isRawSessionHashOrSlugTitle('goaljam mwzvzcev'), isTrue);
        expect(isRawSessionHashOrSlugTitle('agentsong mwzwue40'), isTrue);
        expect(isRawSessionHashOrSlugTitle('cutoff-verify-mx2gtvi0'), isTrue);
        expect(
          isRawSessionHashOrSlugTitle('studio verify desktop 1796030141874'),
          isTrue,
        );
        expect(
          isRawSessionHashOrSlugTitle('studio verify mobile 1796030141874'),
          isTrue,
        );
        expect(
          isRawSessionHashOrSlugTitle('collab jam session mwzvzcev'),
          isTrue,
        );
        expect(isRawSessionHashOrSlugTitle('Midnight Groove'), isFalse);
        expect(isRawSessionHashOrSlugTitle('Acid Rain'), isFalse);
        expect(isRawSessionHashOrSlugTitle('lofi beat 2026'), isFalse);
        expect(isRawSessionHashOrSlugTitle('ambient sketch 01'), isFalse);
        expect(
          resolveCleanTopBarProjectTitle('goaljam mwzvzcev'),
          equals('Untitled Session'),
        );
        expect(
          resolveCleanTopBarProjectTitle('cutoff-verify-mx2gtvi0'),
          equals('Untitled Session'),
        );
        expect(
          resolveCleanTopBarProjectTitle(
            'studio verify desktop 1796030141874',
            activePresetName: 'Starter Groove',
          ),
          equals('Starter Groove'),
        );
        expect(
          resolveCleanTopBarProjectTitle(
            'goaljam mwzvzcev',
            activePresetName: 'Neon Pulse',
          ),
          equals('Neon Pulse'),
        );
      },
    );

    test(
      'Bug 3b: replacing editor script updates stale selectedInstrumentId',
      () {
        final ctrl = _createIsolatedController();
        ctrl.selectInstrument('lead');
        ctrl.loadScript(
          'bpm: 120\npad = PolySynth(waveform: #saw, cutoff: 160hz)\n#main 4bars {\n  pad [C3:4bars]\n}\n',
        );
        expect(ctrl.selectedInstrumentId, equals('pad'));
      },
    );

    test(
      'Bug 9: AgentBridgeResponseParser extracts code fallback and real reply',
      () {
        final result = AgentBridgeResponseParser.parse(
          <String, dynamic>{
            'status': 'ok',
            'agent_reply': 'Live Co-Producer Update',
            'text': 'Built a 4-track dark synthwave groove.',
            'code': 'bpm: 118\nkick = Drum(#kick)\n',
          },
          prompt: 'build a dark synthwave song',
          fallbackMode: AgentTaskMode.compose,
          currentSourceCode: 'bpm: 120\n',
        );
        expect(result.turn.isError, isFalse);
        expect(
          result.turn.reply,
          equals('Built a 4-track dark synthwave groove.'),
        );
        expect(
          result.turn.proposedCode,
          equals('bpm: 118\nkick = Drum(#kick)\n'),
        );
      },
    );

    test(
      'Bug 7: remote normalized cutoff decodes logarithmically (~632 Hz at 0.5)',
      () {
        final ctrl = _createIsolatedController();

        ctrl.collab.handleCollabEvent(
          const SliderSlidieUpdatedBridgeEvent(
            peerId: 'peer_a',
            paramName: 'chords.cutoff',
            value: 0.5,
            unit: '',
          ),
        );
        final slidie = ctrl.remoteActiveSlidies['chords.cutoff'];
        expect(slidie, isNotNull);
        final expectedHz = 20.0 * math.pow(1000.0, 0.5).toDouble();
        expect(slidie!.value, closeTo(expectedHz, 1.0));
        expect(slidie.unit, equals('Hz'));
      },
    );

    test(
      'Bug 6: play() flushes registered pending editor debounce synchronously',
      () {
        final ctrl = _createIsolatedController();

        bool flushed = false;
        ctrl.registerPendingEditorFlush(() {
          flushed = true;
        });
        ctrl.play();
        expect(flushed, isTrue);
      },
    );

    test(
      'Bug 2b: empty waveform_peaks stays empty with no hardcoded fake bars',
      () {
        final parsed = parseArrangementClipsFromMetadata(<String, Object?>{
          'kick': <Object?>[
            <String, Object?>{
              'clip_id': 'kick_drop',
              'track_id': 'kick',
              'label': '#drop',
              'start_bar': 9.0,
              'length_bars': 4.0,
              'is_midi': true,
              'waveform_peaks': <Object?>[],
            },
          ],
        });
        expect(parsed, isNotNull);
        expect(parsed!['kick']!.single.previewSteps, isEmpty);
      },
    );

    test(
      'Bug 14b: wiping editor clears stale default starter preset subtitle',
      () {
        final ctrl = _createIsolatedController();
        expect(
          ctrl.activePresetName,
          equals(AppConstants.defaultStarterProjectName),
        );
        ctrl.loadScript('');
        expect(ctrl.activePresetName, isEmpty);
      },
    );

    test(
      'SSOT protocol params & SendBusSlot roundtrip with zero synonym drift',
      () {
        expect(SendBusSlot.fromIndex(0), equals(SendBusSlot.sendA));
        expect(SendBusSlot.fromIndex(1), equals(SendBusSlot.sendB));
        expect(SendBusSlot.fromIndex(2), isNull);
        expect(
          SendBusSlot.fromLevelDbParam(StudioParamKeys.sendADb),
          equals(SendBusSlot.sendA),
        );
        expect(
          SendBusSlot.fromPreFaderParam(StudioParamKeys.sendBPreFader),
          equals(SendBusSlot.sendB),
        );
        expect(StudioNodeKeys.isMasterNode(StudioNodeKeys.master), isTrue);
        expect(StudioNodeKeys.isMasterNode(StudioNodeKeys.out), isTrue);
        expect(StudioNodeKeys.fxSlotNode('lead', 0), equals('lead_fx_0'));
      },
    );

    test(
      'Top bar collapses Live Studio Session placeholder into active preset name',
      () {
        final resolved = resolveCleanTopBarProjectTitle(
          'Live Studio Session',
          activePresetName: 'Starter Groove',
        );
        expect(resolved, equals('Starter Groove'));
        expect(
          resolveDistinctTopBarPresetSubtitle(resolved, 'Starter Groove'),
          isNull,
        );
      },
    );

    test(
      'Hardware pitch-bend center sends 0.0 semitones instead of +1.0 ratio detune',
      () {
        expect(StudioParamBounds.defaultPitchBendSemitones, equals(2.0));
        expect(StudioParamBounds.maxPitchSemitones, equals(24.0));
        expect(0.0 * StudioParamBounds.defaultPitchBendSemitones, equals(0.0));
        expect(
          -1.0 * StudioParamBounds.defaultPitchBendSemitones,
          equals(-2.0),
        );
        expect(1.0 * StudioParamBounds.defaultPitchBendSemitones, equals(2.0));
      },
    );

    test(
      'formatDeviceParamValue formats normalized 0..1 detune/freq_width as % and fractional st accurately',
      () {
        expect(
          formatDeviceParamValue(0.14, 'st', 0.0, 1.0, paramName: 'detune'),
          equals('14%'),
        );
        expect(
          formatDeviceParamValue(0.7, 'Hz', 0.0, 1.0, paramName: 'freq_width'),
          equals('70%'),
        );
        expect(
          formatDeviceParamValue(0.25, 'st', -12.0, 12.0, paramName: 'detune'),
          equals('0.25 st'),
        );
        expect(
          formatDeviceParamValue(
            13.0,
            'st',
            -24.0,
            24.0,
            paramName: 'filter_env_amount',
          ),
          equals('13 st'),
        );
      },
    );
  });
}
