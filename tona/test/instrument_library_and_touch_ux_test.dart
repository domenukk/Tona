import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/features/sequencer/piano_roll_and_drums_panel.dart';
import 'package:tona/src/features/sequencer/sampler_chop_panel.dart';
import 'package:tona/src/features/studio/instrument_library_picker_dialog.dart';
import 'package:tona/src/features/studio/track_header_column.dart';

TonaStudioController _createController(String script) {
  final dir = Directory.systemTemp.createTempSync('tona_lib_touch_test_');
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

const String _kMinimalSong = '''
bpm: 124
root: C3
scale: #minor

#intro 4bars {
}

song {
    #intro
}
''';

void main() {
  test(
    'applyStdlibKitToSource inserts after headers and replaces existing kit',
    () {
      final inserted = applyStdlibKitToSource(_kMinimalSong, 'club_drum_kit');
      expect(inserted, contains('scale: #minor\nkit: #club_drum_kit\n'));

      final replaced = applyStdlibKitToSource(inserted, '#lofi');
      expect(replaced, contains('kit: #lofi'));
      expect(replaced, isNot(contains('club_drum_kit')));
    },
  );

  test('TrackInstrumentChoice.sampler emits clean unloaded Sample()', () {
    expect(TrackInstrumentChoice.sampler.tonaExpr, equals('Sample()'));
  });

  testWidgets(
    'InstrumentLibraryPickerDialog exposes full stdlib library with search, category filter, and >=44px touch rows',
    (WidgetTester tester) async {
      final controller = _createController(_kMinimalSong);
      final entries = buildInstrumentLibraryEntries(
        controller,
        mode: InstrumentLibraryMode.addTrack,
      );
      expect(entries.length, greaterThanOrEqualTo(100));
      expect(entries.any((e) => e.moduleOrPreset == 'CathedralOrgan'), isTrue);
      expect(entries.any((e) => e.kitSlug == 'club_drum_kit'), isTrue);

      InstrumentLibrarySelection? picked;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Builder(
              builder:
                  (BuildContext ctx) => TextButton(
                    onPressed: () async {
                      picked = await InstrumentLibraryPickerDialog.show(
                        ctx,
                        controller: controller,
                        mode: InstrumentLibraryMode.addTrack,
                      );
                    },
                    child: const Text('Open'),
                  ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('instrument_library_picker_dialog')),
        findsOneWidget,
      );
      await tester.enterText(
        find.byKey(const Key('instrument_library_search_field')),
        'Cathedral',
      );
      await tester.pumpAndSettle();

      final organRow = find.byKey(
        const Key('instrument_library_item_std_cathedralorgan'),
      );
      expect(organRow, findsOneWidget);
      expect(tester.getSize(organRow).height, greaterThanOrEqualTo(44.0));

      await tester.tap(organRow);
      await tester.pumpAndSettle();
      expect(picked?.moduleOrPreset, equals('CathedralOrgan'));
      expect(picked?.tonaExpr, equals('CathedralOrgan()'));

      applyInstrumentLibrarySelection(
        controller,
        picked!,
        mode: InstrumentLibraryMode.addTrack,
      );
      expect(
        controller.sourceCode,
        contains('cathedral_organ = CathedralOrgan()'),
      );
      expect(controller.sourceCode, isNot(contains('cathedral_organ [')));
    },
  );

  testWidgets(
    'spawning Sampler creates unloaded Sample() without prefill and shows honest empty state',
    (WidgetTester tester) async {
      final controller = _createController(_kMinimalSong);
      controller.spawnInstrument(varName: 'sampler', moduleType: 'Sample');
      expect(controller.sourceCode, contains('sampler = Sample()'));
      expect(controller.sourceCode, isNot(contains('drum_break_120bpm.wav')));
      expect(controller.sourceCode, isNot(contains('sampler [')));
      expect(controller.clipsForTrack('sampler'), isEmpty);

      controller.selectInstrument('sampler');
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 900.0,
              height: 300.0,
              child: SamplerChopStudioPanel(
                controller: controller,
                showTitleText: false,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('sampler_unloaded_empty_state_sampler')),
        findsOneWidget,
      );
      // Duplicate 'Sampler' title text hidden while keeping the icon badge.
      expect(
        find.byKey(const Key('sampler_toolbar_title_badge')),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: find.byKey(const Key('sampler_toolbar_title_badge')),
          matching: find.text('Sampler'),
        ),
        findsNothing,
      );
    },
  );

  testWidgets(
    'phone 390x844 Piano Roll enforces touch-friendly >=24px step width on 64-step pattern',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(390.0, 844.0);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = _createController(AppConstants.defaultStarterScript);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 390.0,
              height: 700.0,
              child: PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final hScrollFinder = find.byKey(
        const Key('piano_roll_horizontal_scroll'),
      );
      expect(hScrollFinder, findsOneWidget);
      final hScroll = tester.widget<SingleChildScrollView>(hScrollFinder);
      final stepsLen = controller.activeMelodicSequence?.steps.length ?? 0;
      expect(stepsLen, greaterThanOrEqualTo(32));
      final contentW = (hScroll.child as SizedBox).width ?? 0.0;
      expect(contentW / stepsLen, greaterThanOrEqualTo(23.5));
    },
  );

  testWidgets(
    'Add Track menu exposes From Library and empty Piano Roll exposes single-tap + Create Clip',
    (WidgetTester tester) async {
      final controller = _createController(_kMinimalSong);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Column(
              children: <Widget>[
                AddTrackButton(controller: controller),
                Expanded(child: PianoRollTouchStudio(controller: controller)),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('piano_roll_create_clip_btn')),
        findsOneWidget,
      );
      await tester.tap(find.byKey(const Key('add_track_type_chevron')));
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('add_track_menu_browse_library')),
        findsOneWidget,
      );
    },
  );
}
