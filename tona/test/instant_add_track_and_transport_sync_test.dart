import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/transport_view_model.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/studio/track_header_column.dart';

import 'test_font_loader.dart';

const String _seekCommand = 'seek_to_beat_warm';
const double _seekTargetBeat = 16.25;
const String _firstInstrumentId = 'new_instrument';
const String _secondInstrumentId = 'new_instrument_2';

class _SilentAudioDriver extends WebAudioDriver {
  @override
  void init() {}
  @override
  void setPlaying(bool playing, double bpm) {}
  @override
  void setBpm(double bpm) {}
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
  void setFilterCutoff(double hz) {}
  @override
  void setResonance(double q) {}
}

ArrangementTrackStrip _strip(String trackId, String name) =>
    ArrangementTrackStrip(
      trackId: trackId,
      name: name,
      color: AppConstants.accentCyan,
      volumeDb: 0.0,
      pan: 0.0,
      isMuted: false,
      isSoloed: false,
      isArmed: false,
      sendADb: -60.0,
      sendBDb: -60.0,
      peakLevelL: 0.0,
      peakLevelR: 0.0,
      activePeerTouchHalo: null,
    );

Widget _headerHarness(ValueChanged<StudioIntent> onIntent) => MaterialApp(
  home: Scaffold(
    body: TrackHeaderColumn(
      tracks: <ArrangementTrackStrip>[_strip('1', 'Master')],
      selectedIndex: 0,
      expandedTrackId: null,
      onDispatchIntent: onIntent,
      onToggleMute: (_) {},
      onToggleSolo: (_) {},
      onToggleAutomation: (_) {},
    ),
  ),
);

/// Product of every [FadeTransition] / [Opacity] ancestor of [finder] (1.0 = fully visible).
double _effectiveOpacity(WidgetTester tester, Finder finder) {
  var opacity = 1.0;
  for (final Element el in tester.element(finder).debugGetDiagnosticChain()) {
    final widget = el.widget;
    if (widget is FadeTransition) opacity *= widget.opacity.value;
    if (widget is Opacity) opacity *= widget.opacity;
  }
  return opacity;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Instant Add Track', () {
    testWidgets(
      'one tap on + Add Track adds an Instrument track in the same frame',
      (WidgetTester tester) async {
        final intents = <StudioIntent>[];
        await tester.pumpWidget(_headerHarness(intents.add));

        await tester.tap(find.byKey(const Key('add_track_button_pill')));
        await tester.pump();

        final adds = intents.whereType<StudioIntentAddTrack>().toList();
        expect(adds, hasLength(1));
        expect(adds.single.trackType, AddTrackButton.defaultTrackType.label);
        expect(
          find.text(StudioTrackType.drumKit.label),
          findsNothing,
          reason: 'a plain tap must not open the type menu',
        );
      },
    );

    testWidgets(
      'type chevron opens the full type menu without an entrance animation',
      (WidgetTester tester) async {
        final intents = <StudioIntent>[];
        await tester.pumpWidget(_headerHarness(intents.add));

        await tester.tap(find.byKey(const Key('btn_add_track')));
        await tester.pump();

        for (final StudioTrackType t in StudioTrackType.values) {
          expect(find.text(t.label), findsOneWidget);
          expect(
            _effectiveOpacity(tester, find.text(t.label)),
            1.0,
            reason:
                '${t.label} must be fully visible after one frame (no 300 ms fade-in)',
          );
        }

        await tester.tap(find.text(StudioTrackType.drumKit.label));
        await tester.pump();
        final adds = intents.whereType<StudioIntentAddTrack>().toList();
        expect(adds.single.trackType, StudioTrackType.drumKit.label);
      },
    );

    testWidgets(
      'repeated Add Track uses the same id scheme as the Rust script mutation',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentAudioDriver(),
          initialIsPlaying: false,
        );
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        addTearDown(controller.dispose);

        final instrumentLabel = AddTrackButton.defaultTrackType.label;
        for (var i = 0; i < 2; i++) {
          controller.applyStudioIntentLocally(
            StudioIntentAddTrack(
              name: 'New $instrumentLabel',
              trackType: instrumentLabel,
            ),
          );
        }

        final ids =
            controller.lens.instruments.map((i) => i.instrumentId).toList();
        expect(
          ids,
          containsAll(<String>[_firstInstrumentId, _secondInstrumentId]),
        );
        expect(
          ids.where((id) => id.startsWith('new_instrument_')).toList(),
          <String>[_secondInstrumentId],
        );
      },
    );
  });

  group('Transport core sync', () {
    test(
      'seek and play only sync the worker core and never re-seek the AudioWorklet',
      () {
        final commands = <Map<String, dynamic>>[];
        final transport = TransportViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: commands.add,
          initialIsPlaying: false,
        );

        transport.seekToBeat(_seekTargetBeat);
        transport.play();

        final seeks = commands.where((c) => c['cmd'] == _seekCommand).toList();
        expect(seeks, hasLength(2));
        for (final cmd in seeks) {
          expect(cmd['beat'], _seekTargetBeat);
          expect(cmd['target_beat'], _seekTargetBeat);
          expect(cmd['forward_to_audio_worklet'], isFalse);
        }
        expect(seeks.last['is_playing'], isTrue);
      },
    );
  });
}
