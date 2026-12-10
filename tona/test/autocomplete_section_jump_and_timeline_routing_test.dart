import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';

const String _kMultiTrackSong = '''
bpm: 126
root: C3
scale: #minor

kick = Drum(#kick)
snare = Drum(#snare)
sub = SubBass()
brk = Sample("drum_break_120bpm.wav")
vox = Audio()

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    sub [C2 _ _ _  Eb2 _ G2 _]
}

#drop 4bars {
    kick [X _ X _  X _ _ _  X _ _ _  X _ X _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    sub [C2 _ G2 _  F2 _ Eb2 _]
}

song {
    #intro
    #drop
}
''';

TonaStudioController _openController(String script) {
  final dir = Directory.systemTemp.createTempSync('tona_nav_route_test_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  controller.loadScript(script);
  return controller;
}

void main() {
  test(
    'selectTrackByIndex routes drums -> drumMatrix, synth -> pianoRoll, sample/audio -> samplerChops',
    () {
      final controller = _openController(_kMultiTrackSong);
      final strips = controller.arrangementTrackStrips;

      int idxOf(String id) => strips.indexWhere((s) => s.trackId == id);

      controller.selectWorkbenchTab(StudioWorkbenchTab.devices);
      controller.selectTrackByIndex(idxOf('kick'));
      expect(controller.activeTab, equals(StudioWorkbenchTab.drumMatrix));

      controller.selectWorkbenchTab(StudioWorkbenchTab.devices);
      controller.selectTrackByIndex(idxOf('sub'));
      expect(controller.activeTab, equals(StudioWorkbenchTab.pianoRoll));

      controller.selectWorkbenchTab(StudioWorkbenchTab.devices);
      controller.selectTrackByIndex(idxOf('brk'));
      expect(controller.activeTab, equals(StudioWorkbenchTab.samplerChops));

      controller.selectWorkbenchTab(StudioWorkbenchTab.devices);
      controller.selectTrackByIndex(idxOf('vox'));
      expect(controller.activeTab, equals(StudioWorkbenchTab.samplerChops));

      // Unpatterned drum voice (snare in #intro) still routes to drumMatrix.
      controller.selectWorkbenchTab(StudioWorkbenchTab.devices);
      controller.selectTrackByIndex(idxOf('snare'));
      expect(controller.activeTab, equals(StudioWorkbenchTab.drumMatrix));
    },
  );

  testWidgets(
    'Code editor section jump menu and jumpToSection move cursor to target section line and switch from stem tab',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1280.0, 720.0);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = _openController(_kMultiTrackSong);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: TonaCodeEditorPanel(controller: controller)),
        ),
      );
      await tester.pumpAndSettle();

      final dropSec = controller.lens.sections.firstWhere(
        (SectionLens s) => s.name.toLowerCase().contains('drop'),
      );
      final introSec = controller.lens.sections.firstWhere(
        (SectionLens s) => s.name.toLowerCase().contains('intro'),
      );

      final jumpMenu = find.byKey(const Key('editor_section_jump_menu'));
      expect(jumpMenu, findsOneWidget);

      await tester.tap(jumpMenu);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('editor_section_jump_item_drop')));
      await tester.pumpAndSettle();

      expect(controller.activeLineNumber, equals(dropSec.statementSpan.line));
      expect(controller.activeTrackFile, equals('main.tona'));

      // Jump back to #intro while viewing another file tab.
      controller.spawnTrackFile('tracks/01_stem.tona');
      await tester.pumpAndSettle();
      expect(controller.activeTrackFile, equals('tracks/01_stem.tona'));

      controller.jumpToSection('intro');
      await tester.pumpAndSettle();
      expect(controller.activeTrackFile, equals('main.tona'));
      expect(controller.activeLineNumber, equals(introSec.statementSpan.line));
    },
  );
}
