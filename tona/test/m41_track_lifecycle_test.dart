import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';
import 'package:tona/src/features/studio/track_header_column.dart';

import 'test_font_loader.dart';

class _SilentAudioDriver extends WebAudioDriver {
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

class _RecordingStudioController extends TonaStudioController {
  _RecordingStudioController({
    required super.bridge,
    required super.webAudioDriver,
    super.initialIsPlaying,
  });

  final List<StudioIntent> recordedIntents = <StudioIntent>[];

  @override
  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) {
    recordedIntents.add(intent);
    return super.postIntent(intent, clientSeq: clientSeq);
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M4.1 Track Lifecycle UI & Intents', () {
    late List<StudioIntent> dispatchedIntents;

    setUp(() {
      dispatchedIntents = <StudioIntent>[];
    });

    ArrangementTrackStrip createSampleStrip({
      required String trackId,
      required String name,
      Color color = AppConstants.accentCyan,
      bool isMuted = false,
      bool isSoloed = false,
    }) {
      return ArrangementTrackStrip(
        trackId: trackId,
        name: name,
        color: color,
        volumeDb: 0.0,
        pan: 0.0,
        isMuted: isMuted,
        isSoloed: isSoloed,
        isArmed: false,
        sendADb: -60.0,
        sendBDb: -60.0,
        peakLevelL: 0.0,
        peakLevelR: 0.0,
        activePeerTouchHalo: null,
      );
    }

    testWidgets(
      'Add Track button shows options and dispatches StudioIntentAddTrack',
      (WidgetTester tester) async {
        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '1', name: 'Master'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 0,
                expandedTrackId: null,
                onDispatchIntent: (intent) => dispatchedIntents.add(intent),
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );

        final addTrackBtn = find.byKey(const Key('btn_add_track'));
        expect(addTrackBtn, findsOneWidget);

        await tester.tap(addTrackBtn);
        await tester.pumpAndSettle();

        // Verify all 6 track types are presented
        expect(find.text('Instrument'), findsOneWidget);
        expect(find.text('Drum Kit'), findsOneWidget);
        expect(find.text('Audio'), findsOneWidget);
        expect(find.text('Bus / Group'), findsOneWidget);
        expect(find.text('Return'), findsOneWidget);
        expect(find.text('Visual'), findsOneWidget);

        // Select 'Instrument'
        await tester.tap(find.text('Instrument'));
        await tester.pumpAndSettle();

        expect(dispatchedIntents.length, 1);
        final intent = dispatchedIntents.first;
        expect(intent, isA<StudioIntentAddTrack>());
        final addTrack = intent as StudioIntentAddTrack;
        expect(addTrack.trackType, 'Instrument');
        expect(addTrack.name, contains('Instrument'));
      },
    );

    testWidgets(
      'Right-click context menu opens and contains all lifecycle actions',
      (WidgetTester tester) async {
        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '1', name: 'Master'),
          createSampleStrip(trackId: '2', name: 'Synth Lead'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 1,
                expandedTrackId: null,
                onDispatchIntent: (intent) => dispatchedIntents.add(intent),
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );

        // Find the second track header (Synth Lead)
        final synthHeader = find.text('2. Synth Lead');
        expect(synthHeader, findsOneWidget);

        // Secondary click (right click)
        await tester.tap(synthHeader, buttons: kSecondaryMouseButton);
        await tester.pumpAndSettle();

        expect(find.text('Rename'), findsOneWidget);
        expect(find.text('Duplicate Track'), findsOneWidget);
        expect(find.text('Delete Track'), findsOneWidget);
        expect(find.text('Change Color'), findsOneWidget);
        expect(find.text('Move Up'), findsOneWidget);
        expect(find.text('Move Down'), findsOneWidget);
      },
    );

    testWidgets(
      'Context menu Duplicate Track dispatches StudioIntentDuplicateTrack',
      (WidgetTester tester) async {
        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '2', name: 'Bass'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 0,
                expandedTrackId: null,
                onDispatchIntent: (intent) => dispatchedIntents.add(intent),
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );

        await tester.tap(find.text('1. Bass'), buttons: kSecondaryMouseButton);
        await tester.pumpAndSettle();

        await tester.tap(find.text('Duplicate Track'));
        await tester.pumpAndSettle();

        expect(dispatchedIntents.length, 1);
        expect(dispatchedIntents.first, isA<StudioIntentDuplicateTrack>());
        final dup = dispatchedIntents.first as StudioIntentDuplicateTrack;
        expect(dup.trackId, const TrackId(2));
      },
    );

    testWidgets(
      'Context menu Delete Track dispatches StudioIntentDeleteTrack',
      (WidgetTester tester) async {
        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '5', name: 'Percussion'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 0,
                expandedTrackId: null,
                onDispatchIntent: (intent) => dispatchedIntents.add(intent),
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );

        await tester.tap(
          find.text('1. Percussion'),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();

        await tester.tap(find.text('Delete Track'));
        await tester.pumpAndSettle();

        expect(dispatchedIntents.length, 1);
        expect(dispatchedIntents.first, isA<StudioIntentDeleteTrack>());
        final del = dispatchedIntents.first as StudioIntentDeleteTrack;
        expect(del.trackId, const TrackId(5));
      },
    );

    testWidgets(
      'Context menu Move Up/Down dispatches StudioIntentReorderTrack',
      (WidgetTester tester) async {
        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '1', name: 'Track A'),
          createSampleStrip(trackId: '2', name: 'Track B'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 1,
                expandedTrackId: null,
                onDispatchIntent: (intent) => dispatchedIntents.add(intent),
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );

        // Move Up on index 1 -> newIndex: 0
        await tester.tap(
          find.text('2. Track B'),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();

        await tester.tap(find.text('Move Up'));
        await tester.pumpAndSettle();

        expect(dispatchedIntents.length, 1);
        expect(dispatchedIntents.first, isA<StudioIntentReorderTrack>());
        final reorder = dispatchedIntents.first as StudioIntentReorderTrack;
        expect(reorder.trackId, const TrackId(2));
        expect(reorder.newIndex, 0);

        // Move Down on index 0 -> newIndex: 1
        await tester.tap(
          find.text('1. Track A'),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();

        await tester.tap(find.text('Move Down'));
        await tester.pumpAndSettle();

        expect(dispatchedIntents.length, 2);
        expect(dispatchedIntents.last, isA<StudioIntentReorderTrack>());
        final reorderDown = dispatchedIntents.last as StudioIntentReorderTrack;
        expect(reorderDown.trackId, const TrackId(1));
        expect(reorderDown.newIndex, 1);
      },
    );

    testWidgets(
      'Context menu Rename Track dialog dispatches StudioIntentRenameTrack',
      (WidgetTester tester) async {
        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '3', name: 'Original Name'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 0,
                expandedTrackId: null,
                onDispatchIntent: (intent) => dispatchedIntents.add(intent),
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );

        await tester.tap(
          find.text('1. Original Name'),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();

        await tester.tap(find.text('Rename'));
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('input_rename_track')), findsOneWidget);
        await tester.enterText(
          find.byKey(const Key('input_rename_track')),
          'Updated Synth',
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('btn_confirm_rename')));
        await tester.pumpAndSettle();

        expect(dispatchedIntents.length, 1);
        expect(dispatchedIntents.first, isA<StudioIntentRenameTrack>());
        final rename = dispatchedIntents.first as StudioIntentRenameTrack;
        expect(rename.trackId, const TrackId(3));
        expect(rename.name, 'Updated Synth');
      },
    );

    testWidgets(
      'Context menu Change Color dialog dispatches StudioIntentSetTrackColor',
      (WidgetTester tester) async {
        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '4', name: 'Color Track'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 0,
                expandedTrackId: null,
                onDispatchIntent: (intent) => dispatchedIntents.add(intent),
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );

        await tester.tap(
          find.text('1. Color Track'),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();

        await tester.tap(find.text('Change Color'));
        await tester.pumpAndSettle();

        final emeraldChip = find.byKey(const Key('color_chip_#10b981'));
        expect(emeraldChip, findsOneWidget);

        await tester.tap(emeraldChip);
        await tester.pumpAndSettle();

        expect(dispatchedIntents.length, 1);
        expect(dispatchedIntents.first, isA<StudioIntentSetTrackColor>());
        final colorIntent =
            dispatchedIntents.first as StudioIntentSetTrackColor;
        expect(colorIntent.trackId, const TrackId(4));
        expect(colorIntent.colorHex, '#10b981');
      },
    );

    testWidgets(
      'Track header toggle buttons trigger Mute, Solo, and Automation callbacks',
      (WidgetTester tester) async {
        String? mutedTrack;
        String? soloedTrack;
        String? autoTrack;

        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '10', name: 'Audio 1'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 0,
                expandedTrackId: null,
                onDispatchIntent: (intent) => dispatchedIntents.add(intent),
                onToggleMute: (id) => mutedTrack = id,
                onToggleSolo: (id) => soloedTrack = id,
                onToggleAutomation: (id) => autoTrack = id,
              ),
            ),
          ),
        );

        await tester.tap(find.text('M'));
        await tester.pumpAndSettle();
        expect(mutedTrack, '10');

        await tester.tap(find.text('S'));
        await tester.pumpAndSettle();
        expect(soloedTrack, '10');

        await tester.tap(find.byKey(const Key('track_auto_btn_10')));
        await tester.pumpAndSettle();
        expect(autoTrack, '10');
      },
    );

    testWidgets(
      'Add Track button fits in tight header width without overflow',
      (WidgetTester tester) async {
        final strips = <ArrangementTrackStrip>[
          createSampleStrip(trackId: '1', name: 'Tight Track'),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: strips,
                selectedIndex: 0,
                expandedTrackId: null,
                headerWidth: 80.0,
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );

        final addTrackBtn = find.byKey(const Key('btn_add_track'));
        expect(addTrackBtn, findsOneWidget);
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'In mounted CenterArrangementTimeline, AddTrackButton is present and dispatches StudioIntentAddTrack',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentAudioDriver(),
          initialIsPlaying: false,
        );
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        addTearDown(controller.dispose);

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
        await tester.pumpAndSettle();

        final addTrackButtonFinder = find.byType(AddTrackButton);
        expect(addTrackButtonFinder, findsOneWidget);

        final addTrackByKey = find.byKey(const Key('add_track_button'));
        expect(addTrackByKey, findsOneWidget);

        // The pill adds an Instrument instantly; the chevron opens the type menu.
        await tester.tap(find.byKey(const Key('btn_add_track')));
        await tester.pumpAndSettle();

        expect(find.text('Instrument'), findsOneWidget);
        await tester.tap(find.text('Instrument'));
        await tester.pumpAndSettle();

        final addIntents =
            controller.recordedIntents
                .whereType<StudioIntentAddTrack>()
                .toList();
        expect(addIntents, isNotEmpty);
        expect(addIntents.first.trackType, 'Instrument');
      },
    );

    testWidgets(
      'In mounted CenterArrangementTimeline, context menu on track header dispatches intents through controller.postIntent',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentAudioDriver(),
          initialIsPlaying: false,
        );
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        addTearDown(controller.dispose);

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
        await tester.pumpAndSettle();

        final headerFinder = find.byType(TimelineIntegratedTrackHeader);
        expect(headerFinder, findsWidgets);

        // Right-click on the first track header
        await tester.tap(headerFinder.first, buttons: kSecondaryMouseButton);
        await tester.pumpAndSettle();

        expect(find.text('Duplicate Track'), findsOneWidget);
        await tester.tap(find.text('Duplicate Track'));
        await tester.pumpAndSettle();

        final dupIntents =
            controller.recordedIntents
                .whereType<StudioIntentDuplicateTrack>()
                .toList();
        expect(dupIntents, isNotEmpty);

        // Also verify Delete Track dispatches StudioIntentDeleteTrack
        await tester.tap(headerFinder.first, buttons: kSecondaryMouseButton);
        await tester.pumpAndSettle();

        expect(find.text('Delete Track'), findsOneWidget);
        await tester.tap(find.text('Delete Track'));
        await tester.pumpAndSettle();

        final delIntents =
            controller.recordedIntents
                .whereType<StudioIntentDeleteTrack>()
                .toList();
        expect(delIntents, isNotEmpty);
      },
    );

    testWidgets(
      'In mounted CenterArrangementTimeline with useTrackHeaderColumn, TrackHeaderColumn is mounted and AddTrackButton dispatches',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentAudioDriver(),
          initialIsPlaying: false,
        );
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        addTearDown(controller.dispose);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
                useTrackHeaderColumn: true,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(TrackHeaderColumn), findsOneWidget);
        expect(find.byType(AddTrackButton), findsOneWidget);

        await tester.tap(find.byKey(const Key('btn_add_track')));
        await tester.pumpAndSettle();

        expect(find.text('Drum Kit'), findsOneWidget);
        await tester.tap(find.text('Drum Kit'));
        await tester.pumpAndSettle();

        final addIntents =
            controller.recordedIntents
                .whereType<StudioIntentAddTrack>()
                .toList();
        expect(addIntents, isNotEmpty);
        expect(addIntents.first.trackType, 'Drum Kit');
      },
    );

    testWidgets(
      'Gate R M11.3: Long-pressing track clip lane does not delete track, controls have non-zero size & >= 10px font, and unwarped clip does not show hardcoded Warp: Complex Pro',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentAudioDriver(),
          initialIsPlaying: false,
        );
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        addTearDown(controller.dispose);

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
        await tester.pumpAndSettle();

        final initialStrips = controller.arrangementTrackStrips;
        expect(initialStrips, isNotEmpty);
        final firstTrackId = initialStrips.first.trackId;
        final initialCount = initialStrips.length;

        // 1. Long-pressing track clip lane must NOT delete track
        final laneFinder = find.byKey(Key('timeline_track_lane_$firstTrackId'));
        expect(laneFinder, findsOneWidget);
        await tester.longPress(laneFinder);
        await tester.pumpAndSettle();
        expect(controller.arrangementTrackStrips.length, equals(initialCount));
        expect(
          controller.recordedIntents.whereType<StudioIntentDeleteTrack>(),
          isEmpty,
        );

        // 2. Every track header control (+ Add Track, track title, M/S + SVG R/A, +Cue) has non-zero Size and fontSize >= 10.0
        for (final label in <String>['+ Add Track', '+Cue', 'M', 'S']) {
          final f = find.text(label);
          expect(f, findsWidgets, reason: 'Expected visible text "$label"');
          for (final Element el in f.evaluate()) {
            final box = el.renderObject as RenderBox;
            expect(
              box.size.width,
              greaterThan(0.0),
              reason: 'Zero width for "$label"',
            );
            expect(
              box.size.height,
              greaterThan(0.0),
              reason: 'Zero height for "$label"',
            );
            final textWidget = el.widget as Text;
            if (textWidget.style?.fontSize != null) {
              expect(textWidget.style!.fontSize, greaterThanOrEqualTo(10.0));
            }
          }
        }
        for (final Key iconBtnKey in <Key>[
          Key('track_arm_btn_$firstTrackId'),
          Key('track_auto_btn_$firstTrackId'),
        ]) {
          final Size btnSize = tester.getSize(find.byKey(iconBtnKey));
          expect(btnSize.width, greaterThan(0.0));
          expect(btnSize.height, greaterThan(0.0));
        }

        // 3. Expanding a track's automation sub-lane does not display hardcoded 'Warp: Complex Pro' when clip has no warp mode
        controller.toggleTrackAutomationSubLane(firstTrackId);
        await tester.pumpAndSettle();
        expect(find.textContaining('Warp: Complex Pro'), findsNothing);
        expect(
          find.byKey(
            Key('timeline_automation_sublane_footer_badge_$firstTrackId'),
          ),
          findsOneWidget,
        );

        // 4. Tapping tempo node does not cycle time signature; dedicated time-signature pill cycles it
        final sigBefore = controller.masterTempoMap.first.timeSignature;
        final nodeFinder = find.byKey(const Key('tempo_map_node_0'));
        expect(nodeFinder, findsOneWidget);
        await tester.tap(nodeFinder);
        await tester.pumpAndSettle();
        expect(
          controller.masterTempoMap.first.timeSignature,
          equals(sigBefore),
        );

        final sigPillFinder = find.byKey(
          const Key('timeline_time_signature_pill'),
        );
        expect(sigPillFinder, findsOneWidget);
        await tester.tap(sigPillFinder);
        await tester.pumpAndSettle();
        expect(
          controller.masterTempoMap.first.timeSignature,
          isNot(equals(sigBefore)),
        );
      },
    );
  });
}
