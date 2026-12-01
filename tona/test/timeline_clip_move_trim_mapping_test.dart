import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';

import 'test_font_loader.dart';

/// Real timeline gestures on the real `CenterArrangementTimeline` + native `tonalang` FFI:
/// every move / move-to-track / edge trim must be exactly one song edit, applied on release,
/// and land in `song { }` where the timeline showed it.

const String _kTwoTrackSong = '''bpm: 120
lead = PolySynth(waveform: #saw)
bass = PolySynth(waveform: #sine)

#intro 4bars {
    lead [C4 E4 G4 B4]
    bass [C2 _ C2 _]
}

#drop 4bars {
    lead [C5 B4 G4 E4]
    bass [C2 C2 G1 C2]
}

song {
    #intro
    #drop
}
''';

const String _kLead = 'lead';
const String _kBass = 'bass';
const String _kLeadIntro = 'lead_intro';
const String _kMoveEvent = 'move_arrangement_clip';
const String _kTrimEvent = 'trim_arrangement_clip';
const String _kGainEvent = 'update_clip_gain_and_tension';
const String _kEventKind = 'event_kind';
const double _kBeatsPerBar = 4.0;
const int _kDragSteps = 24;
const Size _kViewSize = Size(1600, 900);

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

class _RecordingController extends TonaStudioController {
  _RecordingController({required super.bridge, required super.webAudioDriver})
    : super(initialIsPlaying: false);

  final List<Map<String, dynamic>> events = <Map<String, dynamic>>[];

  @override
  void dispatchStudioEvent(Map<String, dynamic> rawEventPayload) {
    events.add(Map<String, dynamic>.of(rawEventPayload));
    super.dispatchStudioEvent(rawEventPayload);
  }

  List<Map<String, dynamic>> eventsOfKind(String kind) =>
      events.where((e) => e[_kEventKind] == kind).toList(growable: false);
}

Future<_RecordingController> _mountTimeline(WidgetTester tester) async {
  tester.view.physicalSize = _kViewSize;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
  final storage = Directory.systemTemp.createTempSync('tona_clip_mapping_');
  addTearDown(() => storage.deleteSync(recursive: true));
  final bridge = TonaRustBridge.open(storageDirPath: storage.path);
  expect(
    bridge.isNativeFfiBound,
    isTrue,
    reason: 'needs the native tonalang library (TONALANG_LIB_PATH)',
  );
  final controller = _RecordingController(
    bridge: bridge,
    webAudioDriver: _SilentWebAudioDriver(),
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(_kTwoTrackSong, quantized: false);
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
  controller.events.clear();
  return controller;
}

/// Drags [finder] by [offset] in small steps, recording the source after every step.
Future<List<String>> _drag(
  WidgetTester tester,
  TonaStudioController controller,
  Finder finder,
  Offset offset, {
  Offset? start,
}) async {
  final sourcesDuringDrag = <String>[];
  final gesture = await tester.startGesture(start ?? tester.getCenter(finder));
  await tester.pump();
  final step = offset / _kDragSteps.toDouble();
  for (int i = 0; i < _kDragSteps; i++) {
    await gesture.moveBy(step);
    await tester.pump(const Duration(milliseconds: 8));
    sourcesDuringDrag.add(controller.sourceCode);
  }
  await gesture.up();
  await tester.pumpAndSettle();
  return sourcesDuringDrag;
}

double _barPx(TonaStudioController controller) =>
    _kBeatsPerBar * controller.arranger.pxPerBeat;

String _collapseSpaces(String raw) =>
    raw.trim().split(' ').where((String t) => t.isNotEmpty).join(' ');

/// The `song { }` block with whitespace runs collapsed (the formatter aligns columns).
String _songBlock(String source) => source
    .substring(source.indexOf('song {'))
    .split('\n')
    .map(_collapseSpaces)
    .where((l) => l.isNotEmpty)
    .join('\n');

/// The clip exactly as the timeline lane of [trackId] renders it.
ArrangementClipBlock? _laneClip(
  TonaStudioController controller,
  String trackId,
  String clipId,
) =>
    controller
        .clipsForTrack(trackId)
        .where((c) => c.clipId == clipId)
        .firstOrNull;

void _expectOneCommitAndNoLiveEdits(
  _RecordingController controller,
  List<String> sourcesDuringDrag,
  String sourceBefore,
  String eventKind,
) {
  expect(
    sourcesDuringDrag.every((s) => s == sourceBefore),
    isTrue,
    reason: 'the song must not change while the pointer is still down',
  );
  expect(controller.eventsOfKind(eventKind), hasLength(1));
  expect(controller.eventsOfKind(_kGainEvent), isEmpty);
  expect(controller.arranger.activeDragClipId, isNull);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'dragging a clip right by one bar moves its song row by one bar',
    (tester) async {
      final controller = await _mountTimeline(tester);
      final before = controller.sourceCode;
      final during = await _drag(
        tester,
        controller,
        find.byKey(const Key('clip_move_handle_$_kLeadIntro')),
        Offset(_barPx(controller), 0.0),
      );

      _expectOneCommitAndNoLiveEdits(controller, during, before, _kMoveEvent);
      final moved = _laneClip(controller, _kLead, _kLeadIntro);
      expect(moved, isNotNull);
      expect(moved?.startBeat, _kBeatsPerBar);
      expect(
        _songBlock(controller.sourceCode),
        'song {\n#intro\n#drop\nlead 1 _ dur: 8bars\n'
        'lead 2 #intro dur: 4bars name: "$_kLeadIntro"\n'
        'lead 6 #drop from: 4beats dur: 12beats name: "lead_drop"\n}',
      );
      final drop = _laneClip(controller, _kLead, 'lead_drop');
      expect(drop?.startBeat, 5 * _kBeatsPerBar, reason: 'last-wins trim');
      expect(drop?.durationBeats, 3 * _kBeatsPerBar);
      expect(
        controller.clipsForTrack(_kBass).map((c) => c.clipId),
        containsAll(<String>['bass_intro', 'bass_drop']),
      );
    },
  );

  testWidgets(
    'dragging a clip down one track and right one bar moves it there',
    (tester) async {
      final controller = await _mountTimeline(tester);
      final rowPitch =
          tester
              .getTopLeft(find.byKey(const Key('timeline_track_lane_$_kBass')))
              .dy -
          tester
              .getTopLeft(find.byKey(const Key('timeline_track_lane_$_kLead')))
              .dy;
      expect(rowPitch, greaterThan(0.0));
      final before = controller.sourceCode;
      final handle = find.byKey(const Key('clip_move_handle_$_kLeadIntro'));
      final gesture = await tester.startGesture(tester.getCenter(handle));
      await tester.pump();
      final step =
          Offset(_barPx(controller), rowPitch) / _kDragSteps.toDouble();
      final during = <String>[];
      for (int i = 0; i < _kDragSteps; i++) {
        await gesture.moveBy(step);
        await tester.pump(const Duration(milliseconds: 8));
        during.add(controller.sourceCode);
      }
      expect(
        find.byKey(const ValueKey<String>('clip_drag_ghost_$_kLeadIntro')),
        findsOneWidget,
        reason: 'the target track previews the drop',
      );
      expect(controller.arranger.activeDragClipId, _kLeadIntro);
      await gesture.up();
      await tester.pumpAndSettle();

      _expectOneCommitAndNoLiveEdits(controller, during, before, _kMoveEvent);
      expect(
        controller.eventsOfKind(_kMoveEvent).single['target_track_id'],
        _kBass,
      );
      final moved = _laneClip(controller, _kBass, _kLeadIntro);
      expect(moved, isNotNull);
      expect(moved?.startBeat, _kBeatsPerBar);
      expect(
        controller.clipsForTrack(_kLead).map((c) => c.clipId),
        isNot(contains(_kLeadIntro)),
      );
      expect(
        controller.sourceCode,
        contains('#bass_intro_clip 4bars {\n    bass [C4 E4 G4 B4]\n}'),
      );
      expect(
        _songBlock(controller.sourceCode),
        contains('bass 2 #bass_intro_clip dur: 4bars name: "$_kLeadIntro"'),
      );
    },
  );

  testWidgets('dragging the right edge one bar left shortens dur by one bar', (
    tester,
  ) async {
    final controller = await _mountTimeline(tester);
    final before = controller.sourceCode;
    final during = await _drag(
      tester,
      controller,
      find.byKey(const Key('clip_trim_right_$_kLeadIntro')),
      Offset(-_barPx(controller), 0.0),
    );

    _expectOneCommitAndNoLiveEdits(controller, during, before, _kTrimEvent);
    final trimmed = _laneClip(controller, _kLead, _kLeadIntro);
    expect(trimmed?.startBeat, 0.0);
    expect(trimmed?.durationBeats, 3 * _kBeatsPerBar);
    expect(
      _songBlock(controller.sourceCode),
      contains('lead 1 #intro dur: 3bars name: "$_kLeadIntro"'),
    );
  });

  testWidgets(
    'dragging the left edge one bar right trims the start with from:',
    (tester) async {
      final controller = await _mountTimeline(tester);
      final before = controller.sourceCode;
      final during = await _drag(
        tester,
        controller,
        find.byKey(const Key('clip_trim_left_$_kLeadIntro')),
        Offset(_barPx(controller), 0.0),
      );

      _expectOneCommitAndNoLiveEdits(controller, during, before, _kTrimEvent);
      final trimmed = _laneClip(controller, _kLead, _kLeadIntro);
      expect(trimmed?.startBeat, _kBeatsPerBar);
      expect(trimmed?.durationBeats, 3 * _kBeatsPerBar);
      expect(trimmed?.slipOffsetBeats, _kBeatsPerBar);
      expect(
        _songBlock(controller.sourceCode),
        contains('lead 2 #intro from: 4beats dur: 3bars name: "$_kLeadIntro"'),
      );
    },
  );

  testWidgets(
    'a vertical wiggle on the clip body commits gain once on release',
    (tester) async {
      final controller = await _mountTimeline(tester);
      final body = find.byKey(const Key('clip_slip_handle_$_kLeadIntro'));
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
      addTearDown(() async {
        if (HardwareKeyboard.instance.isAltPressed) {
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        }
        if (HardwareKeyboard.instance.isControlPressed) {
          await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        }
      });
      await tester.pump();
      await _drag(tester, controller, body, const Offset(0.0, -24.0));
      await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pump();

      expect(controller.eventsOfKind(_kGainEvent), hasLength(1));
      expect(controller.eventsOfKind(_kMoveEvent), isEmpty);
    },
  );
}
