import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';

import 'test_font_loader.dart';

class _NoopWebAudioDriver extends WebAudioDriver {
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

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {}
}

const String _kAdjacentMultiClipFixture = '''
bpm: 128
meter: 4/4

lead = PolySynth(waveform: #saw, cutoff: 1400hz)
pad = Sine(attack: 100ms, release: 300ms)

mix {
    lead -3db
    pad -6db
}

#intro 4bars {
    lead [C4 _ E4 _ G4 _ B4 _]
    pad [C3 _ _ _ G3 _ _ _]
}

song {
    lead 2 #intro dur: 1bar name: "lead_a"
    lead 3 #intro dur: 1bar name: "lead_b"
    pad 2 #intro dur: 1bar name: "pad_a"
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M40.8 Mounted Single-Pass Multi-Clip Drag, Duplicate, & Atomic Undo', () {
    testWidgets(
      'Mounted pointer drag move on N=3 selected clips (including adjacent lead_a -> lead_b span) commits in ONE batch_clip_mutations pass & reverts in ONE undo step',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280.0, 720.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _NoopWebAudioDriver(),
          initialScript: _kAdjacentMultiClipFixture,
          initialIsPlaying: false,
        );
        controller.loadScript(_kAdjacentMultiClipFixture, quantized: false);
        controller.syncStoreSlicesFromCurrentState();
        addTearDown(() async {
          await tester.pumpWidget(const SizedBox.shrink());
          controller.dispose();
        });

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pump();

        // Select all 3 clips (lead_a at bar 2, lead_b adjacent at bar 3, pad_a at bar 2).
        controller.setSelectedArrangementClipIds(<String>[
          'lead_a',
          'lead_b',
          'pad_a',
        ], primaryClipId: 'lead_a');
        await tester.pump();

        final beforeSource = controller.sourceCode;
        final logStartIdx = controller.studioEventLog.length;

        // Drag `lead_a` right by +1 bar (+4 beats = 112px at default 28 px/beat) directly onto `lead_b`'s prior bar 3 span!
        final leadABody = find.byKey(const Key('clip_slip_handle_lead_a'));
        expect(leadABody, findsOneWidget);
        await tester.timedDrag(
          leadABody,
          const Offset(140.0, 0.0),
          const Duration(milliseconds: 120),
        );
        await tester.pumpAndSettle();

        final emitted = controller.studioEventLog.sublist(logStartIdx);
        final singleMoves =
            emitted
                .where((e) => e['event_kind'] == 'move_arrangement_clip')
                .toList();
        final batchEvents =
            emitted
                .where((e) => e['event_kind'] == 'batch_clip_mutations')
                .toList();

        expect(
          singleMoves,
          isEmpty,
          reason:
              'Multi-clip pointer drag must NEVER emit a separate single-clip move_arrangement_clip pass for leadClipId',
        );
        expect(
          batchEvents.length,
          equals(1),
          reason:
              'Multi-clip pointer drag must commit in exactly 1 batch_clip_mutations event',
        );

        final muts = batchEvents.single['mutations'] as List<Object?>;
        expect(
          muts.length,
          equals(3),
          reason:
              'Single batch_clip_mutations must include lead_a AND both siblings',
        );
        expect(controller.sourceCode.contains('"lead_a"'), isTrue);
        expect(
          controller.sourceCode.contains('"lead_b"'),
          isTrue,
          reason:
              'Adjacent lead_b must not be clobbered when lead_a shifts onto its old bar',
        );
        expect(controller.sourceCode.contains('"pad_a"'), isTrue);

        // Single undo restores ALL 3 clips (including lead_a!) to exact pre-drag source.
        controller.undoLastOperation();
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          equals(beforeSource),
          reason:
              '1 single undo step must revert lead_a, lead_b, and pad_a together',
        );

        // Multi-clip right-trim on lead_a + pad_a commits in ONE batch_clip_mutations pass + ONE undo step.
        controller.setSelectedArrangementClipIds(<String>[
          'lead_a',
          'pad_a',
        ], primaryClipId: 'lead_a');
        await tester.pump();
        final logBeforeTrim = controller.studioEventLog.length;
        final rightTrimSlot = find.byKey(
          const ValueKey<String>('clip_trim_right_slot_lead_a'),
        );
        expect(rightTrimSlot, findsOneWidget);
        await tester.timedDrag(
          rightTrimSlot,
          const Offset(84.0, 0.0),
          const Duration(milliseconds: 120),
        );
        await tester.pumpAndSettle();

        final trimEmitted = controller.studioEventLog.sublist(logBeforeTrim);
        expect(
          trimEmitted.where((e) => e['event_kind'] == 'trim_arrangement_clip'),
          isEmpty,
          reason:
              'Multi-clip trim must NEVER emit a separate single-clip trim_arrangement_clip pass',
        );
        expect(
          trimEmitted
              .where((e) => e['event_kind'] == 'batch_clip_mutations')
              .length,
          equals(1),
          reason:
              'Multi-clip trim must commit in 1 single batch_clip_mutations event',
        );
        controller.undoLastOperation();
        await tester.pumpAndSettle();
        expect(controller.sourceCode, equals(beforeSource));

        // Multi-clip Cmd+D duplicate also executes in 1 batch_clip_mutations pass + 1 undo step.
        controller.setSelectedArrangementClipIds(<String>['lead_a', 'pad_a']);
        await tester.pump();
        final logBeforeDup = controller.studioEventLog.length;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyD);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyD);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();

        final dupEmitted = controller.studioEventLog.sublist(logBeforeDup);
        expect(
          dupEmitted.where(
            (e) => e['event_kind'] == 'duplicate_arrangement_clip',
          ),
          isEmpty,
          reason:
              'Multi-clip Cmd+D must not loop duplicate_arrangement_clip per clip',
        );
        expect(
          dupEmitted
              .where((e) => e['event_kind'] == 'batch_clip_mutations')
              .length,
          equals(1),
          reason:
              'Multi-clip Cmd+D must emit 1 single batch_clip_mutations event',
        );
        controller.undoLastOperation();
        await tester.pumpAndSettle();
        expect(controller.sourceCode, equals(beforeSource));
      },
    );
  });
}
