import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M13.6 Step 1: Code tabs mirror workspace files and clicking lane 0 opens its owning file at declaration line',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1600, 1000));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_m13_6_step1_${DateTime.now().microsecondsSinceEpoch}',
      );
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(bridge: bridge);
      addTearDown(controller.dispose);

      await controller.initialize(startTelemetryLoop: false);
      controller.loadScript('''
bpm: 128
root: C3
scale: #minor

let sub = SubBass()
sub.notes("C2 - C2 - G1 - A#1 -")

let lead = PolySynth()
lead.notes("C4 - E4 - G4 - B4 -")

song {
  @loop {
    sub: 0.bar..2.bar
    lead: 0.bar..2.bar
  }
}
''', quantized: false);

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pump(const Duration(milliseconds: 120));

      // The Code view mirrors real files only: this single-file song has no
      // `use "tracks/..."` lines, so main.tona is the one (and only) tab.
      expect(controller.workspaceTrackFiles, equals(<String>['main.tona']));

      for (final filePath in controller.workspaceTrackFiles) {
        expect(
          find.byKey(ValueKey<String>('code_file_tab_$filePath')),
          findsOneWidget,
        );
      }

      controller.selectTrackFile('main.tona');
      await tester.pump(const Duration(milliseconds: 50));
      expect(controller.activeTrackFile, equals('main.tona'));

      // Clicking lane 0 keeps the full song source and focuses its declaration.
      controller.selectTrackByIndex(0);
      await tester.pump(const Duration(milliseconds: 80));

      final track0 = controller.arrangementTrackStrips.first.trackId;
      expect(track0, equals('sub'));
      expect(controller.activeTrackFile, equals('main.tona'));
      expect(controller.activeFileSourceCode, equals(controller.sourceCode));
      expect(controller.activeLineNumber, greaterThanOrEqualTo(1));
      final activeLines = controller.activeFileSourceCode.split('\n');
      final declLineText =
          activeLines[(controller.activeLineNumber - 1).clamp(
            0,
            activeLines.length - 1,
          )];
      expect(declLineText, contains(track0));
    },
  );

  testWidgets(
    'M13.6 Step 2: Adding a lane creates tracks/<name>.tona tab with template declaration',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1600, 1000));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_m13_6_step2_${DateTime.now().microsecondsSinceEpoch}',
      );
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(bridge: bridge);
      addTearDown(controller.dispose);

      await controller.initialize(startTelemetryLoop: false);
      controller.loadScript('''
bpm: 128
let sub = SubBass()
sub.notes("C2 - C2 -")
''', quantized: false);

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pump(const Duration(milliseconds: 100));

      expect(
        controller.workspaceTrackFiles.contains('tracks/arp.tona'),
        isFalse,
      );

      // Trigger Add Track via StudioIntentAddTrack (same intent dispatched by UI Add Track)
      controller.postIntent(
        const StudioIntentAddTrack(trackType: 'Synth', name: 'arp'),
      );
      await tester.pump(const Duration(milliseconds: 100));

      expect(controller.workspaceTrackFiles, contains('tracks/arp.tona'));
      expect(
        find.byKey(const ValueKey<String>('code_file_tab_tracks/arp.tona')),
        findsOneWidget,
      );
      expect(find.byKey(const Key('track_file_tab_arp.tona')), findsOneWidget);

      final arpSource = controller.trackFileSource('tracks/arp.tona');
      expect(
        arpSource,
        anyOf(contains('arp = PolySynth {'), contains('arp = PolySynth(')),
      );
      expect(arpSource, isNot(contains('let arp =')));

      controller.spawnTrackFile('tracks/pad.tona');
      final padSource = controller.trackFileSource('tracks/pad.tona');
      expect(padSource, contains('pad = PolySynth('));
      expect(padSource, isNot(contains('let pad =')));
    },
  );

  testWidgets(
    'M13.6 Step 3: Dragging a clip on lane 0 from bar 0 to bar 2 updates lane 0 tab text while lane 1 tab text is byte-for-byte unchanged',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1600, 1000));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_m13_6_step3_${DateTime.now().microsecondsSinceEpoch}',
      );
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(bridge: bridge);
      addTearDown(controller.dispose);

      await controller.initialize(startTelemetryLoop: false);
      controller.loadScript('''
bpm: 128
sub = PolySynth()
lead = PolySynth()
#intro 2bars {
  sub [C2 _ C2 _  G1 _ Bb1 _]
  lead [C4 _ E4 _  G4 _ B4 _]
}
song {
    sub   1  #intro  dur: 2bars
    lead  1  #intro  dur: 2bars
}
''', quantized: false);

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pump(const Duration(milliseconds: 100));

      final lane0Track = controller.arrangementTrackStrips[0].trackId;
      final lane1Track = controller.arrangementTrackStrips[1].trackId;
      String songRowFor(String trackId) => controller.sourceCode
          .split('\n')
          .firstWhere(
            (String l) =>
                l.trim().startsWith('$trackId ') &&
                !l.contains('=') &&
                !l.contains('['),
          );

      // No synthetic lane tabs: both lanes are edited through main.tona.
      expect(controller.workspaceTrackFiles, equals(<String>['main.tona']));
      final lane1RowBefore = songRowFor(lane1Track);

      final lane0Clips = controller.clipsForTrack(lane0Track);
      expect(lane0Clips, isNotEmpty);
      final clip0 = lane0Clips.first;

      // Move clip on lane 0 from bar 1 (beat 0) to bar 3 (beat 8.0)
      controller.beginArrangementClipDrag(clip0.clipId);
      controller.moveArrangementClipToBeat(
        clip0.clipId,
        8.0,
        trackId: lane0Track,
        commit: true,
      );
      controller.endArrangementClipDrag(clip0.clipId, commit: true);
      await tester.pump(const Duration(milliseconds: 100));

      expect(controller.activeTrackFile, equals('main.tona'));
      expect(
        songRowFor(lane0Track),
        allOf(contains('3'), contains('#intro'), contains('dur: 2bars')),
      );
      expect(songRowFor(lane1Track), equals(lane1RowBefore));
    },
  );

  testWidgets(
    'M13.6 Step 4: Typing a song row in active lane tab creates a new StudioArrangementClip on that lane spanning bars 2..4',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1600, 1000));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_m13_6_step4_${DateTime.now().microsecondsSinceEpoch}',
      );
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(bridge: bridge);
      addTearDown(controller.dispose);

      await controller.initialize(startTelemetryLoop: false);
      controller.addTrack('arp', moduleType: 'PolySynth');
      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pump(const Duration(milliseconds: 100));

      controller.selectTrackFile('tracks/arp.tona');
      await tester.pump(const Duration(milliseconds: 60));
      expect(controller.activeTrackFile, equals('tracks/arp.tona'));

      const editedArpTabSource = '''
let arp = PolySynth()
arp.notes("C4 - E4 - G4 - B4 -")
song {
  @loop { arp: 2.bar..4.bar }
}
''';

      final editorField = find.byKey(AppConstants.codeEditorTextFieldKey);
      if (editorField.evaluate().isNotEmpty) {
        await tester.enterText(editorField, editedArpTabSource);
        // Wait for 60ms debounce
        await tester.pump(const Duration(milliseconds: 120));
      } else {
        controller.updateActiveFileSourceCode(editedArpTabSource);
        await tester.pump(const Duration(milliseconds: 120));
      }

      final arpClips = controller.clipsForTrack('arp');
      final matchingClip = arpClips.where(
        (StudioArrangementClip c) =>
            (c.startBar - 2.0).abs() < 0.05 && (c.endBar - 4.0).abs() < 0.05,
      );
      expect(matchingClip, isNotEmpty);
      expect(
        controller.arrangementClips.any(
          (StudioArrangementClip c) =>
              c.trackId == 'arp' &&
              (c.startBar - 2.0).abs() < 0.05 &&
              (c.lengthBars - 2.0).abs() < 0.05,
        ),
        isTrue,
      );
    },
  );
}
