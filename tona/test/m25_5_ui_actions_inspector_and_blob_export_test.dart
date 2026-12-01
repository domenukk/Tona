import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

Future<TonaStudioController> _createInitializedController() async {
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(),
    initialIsPlaying: false,
  );
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  return controller;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group(
    'M25.5-A UI Actions, Right Inspector Sync, Blob Export, & Mobile Sheet Guards',
    () {
      testWidgets(
        '1. StudioShortcutAction.save routes to controller.saveProject() (SaveState.savedLocal) in both CommandPaletteModal and LiveStudioAppShell',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(tester.view.resetPhysicalSize);

          final controller = await _createInitializedController();
          addTearDown(controller.dispose);

          controller.updateSaveState(const SaveState.saving());
          expect(controller.saveState.isSavedLocal, isFalse);

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(body: CommandPaletteModal(controller: controller)),
            ),
          );
          await tester.pumpAndSettle();

          final paletteState = tester.state<CommandPaletteModalState>(
            find.byType(CommandPaletteModal),
          );
          final saveItem = paletteState.filteredItems.firstWhere(
            (CommandPaletteItem item) =>
                item.shortcutAction == StudioShortcutAction.save,
          );
          saveItem.onExecute();
          await tester.pumpAndSettle();

          expect(controller.saveState.isSavedLocal, isTrue);

          // Also verify Meta+KeyS keyboard shortcut in mounted LiveStudioAppShell invokes controller.saveProject()
          final controller2 = await _createInitializedController();
          addTearDown(controller2.dispose);
          await tester.pumpWidget(LiveStudioAppShell(controller: controller2));
          await tester.pump(const Duration(milliseconds: 120));

          controller2.updateSaveState(const SaveState.saving());
          expect(controller2.saveState.isSavedLocal, isFalse);

          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.keyS);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.keyS);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.pump(const Duration(milliseconds: 150));

          expect(controller2.saveState.isSavedLocal, isTrue);
        },
      );

      testWidgets(
        '2. switchViewArrange vs switchViewPerform are idempotent and separated, record toggles take recording, and openPreferences opens PreferencesModal',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(tester.view.resetPhysicalSize);

          final controller = await _createInitializedController();
          addTearDown(controller.dispose);

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(body: CommandPaletteModal(controller: controller)),
            ),
          );
          await tester.pumpAndSettle();

          final paletteState = tester.state<CommandPaletteModalState>(
            find.byType(CommandPaletteModal),
          );
          CommandPaletteItem itemFor(StudioShortcutAction action) =>
              paletteState.filteredItems.firstWhere(
                (CommandPaletteItem item) => item.shortcutAction == action,
              );

          expect(controller.sessionMatrixMode, isFalse);
          expect(controller.inPlaceMixerVisible, isFalse);

          // Calling switchViewArrange while ALREADY in Arrange MUST stay in Arrange (never toggle into sessionMatrixMode!)
          itemFor(StudioShortcutAction.switchViewArrange).onExecute();
          expect(controller.sessionMatrixMode, isFalse);
          expect(controller.inPlaceMixerVisible, isFalse);

          // Calling switchViewPerform enters sessionMatrixMode; calling it again stays in sessionMatrixMode
          itemFor(StudioShortcutAction.switchViewPerform).onExecute();
          expect(controller.sessionMatrixMode, isTrue);
          itemFor(StudioShortcutAction.switchViewPerform).onExecute();
          expect(controller.sessionMatrixMode, isTrue);

          // Calling switchViewArrange from Perform returns to Arrange
          itemFor(StudioShortcutAction.switchViewArrange).onExecute();
          expect(controller.sessionMatrixMode, isFalse);

          // Enter Mix mode (both inPlaceMixerVisible and horizontalMixerDockMode) and verify switchViewArrange exits both
          controller.toggleInPlaceMixer();
          controller.setHorizontalMixerDockMode(true);
          expect(controller.inPlaceMixerVisible, isTrue);
          expect(controller.horizontalMixerDockMode, isTrue);
          itemFor(StudioShortcutAction.switchViewArrange).onExecute();
          expect(controller.sessionMatrixMode, isFalse);
          expect(controller.inPlaceMixerVisible, isFalse);
          expect(controller.horizontalMixerDockMode, isFalse);

          // Verify StudioShortcutAction.record genuinely dispatches start_take_recording and stop_take_recording
          final eventsBeforeRecord = controller.studioEventLog.length;
          itemFor(StudioShortcutAction.record).onExecute();
          expect(controller.xyMorphRecordArmed, isTrue);
          expect(
            controller.studioEventLog
                .skip(eventsBeforeRecord)
                .any(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'start_take_recording',
                ),
            isTrue,
          );

          final eventsBeforeStop = controller.studioEventLog.length;
          itemFor(StudioShortcutAction.record).onExecute();
          expect(controller.xyMorphRecordArmed, isFalse);
          expect(
            controller.studioEventLog
                .skip(eventsBeforeStop)
                .any(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'stop_take_recording',
                ),
            isTrue,
          );

          // Verify StudioShortcutAction.openPreferences opens PreferencesModal
          expect(find.byType(PreferencesModal), findsNothing);
          itemFor(StudioShortcutAction.openPreferences).onExecute();
          await tester.pumpAndSettle();
          expect(find.byType(PreferencesModal), findsOneWidget);
        },
      );

      test(
        '3. StudioExportFileSaver Web Blob download hook handles >2.5 MB WAV payloads via blob: Object URLs without data: base64 URIs',
        () async {
          StudioExportFileSaver.clearHistoryForTesting();
          addTearDown(StudioExportFileSaver.clearHistoryForTesting);

          String? capturedFilename;
          String? capturedMime;
          int capturedLength = 0;

          StudioExportFileSaver.webDownloadOverrideForTesting = (
            String filename,
            Uint8List bytes,
            String mimeType,
          ) {
            capturedFilename = filename;
            capturedMime = mimeType;
            capturedLength = bytes.length;
            return 'blob:http://127.0.0.1:8089/m25-large-wav-object-url';
          };

          final largeWav = Uint8List(2600044);
          largeWav[0] = 0x52;
          largeWav[1] = 0x49;
          largeWav[2] = 0x46;
          largeWav[3] = 0x46;

          final savedName = await StudioExportFileSaver.saveOrDownload(
            filename: 'm25_master_2_6mb.wav',
            bytes: largeWav,
            mimeType: 'audio/wav',
          );

          expect(savedName, equals('m25_master_2_6mb.wav'));
          expect(capturedFilename, equals('m25_master_2_6mb.wav'));
          expect(capturedMime, equals('audio/wav'));
          expect(capturedLength, equals(2600044));
          expect(
            StudioExportFileSaver.lastWebDownloadObjectUrl,
            equals('blob:http://127.0.0.1:8089/m25-large-wav-object-url'),
          );
          expect(
            StudioExportFileSaver.lastWebDownloadObjectUrl!.startsWith('blob:'),
            isTrue,
          );
          expect(
            StudioExportFileSaver.exportHistoryForTesting.last['objectUrl'],
            equals('blob:http://127.0.0.1:8089/m25-large-wav-object-url'),
          );
        },
      );

      testWidgets(
        '4. Right Inspector Clip & Note selection switching re-seeds all local state with zero bleed, and History bookmark chip runs restoreJjSnapshot once without redundant checkoutJjRevision',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(tester.view.resetPhysicalSize);

          final controller = await _createInitializedController();
          addTearDown(controller.dispose);

          expect(controller.arrangementTrackStrips, isNotEmpty);
          final trackId = controller.arrangementTrackStrips.first.trackId;

          final clipA = ArrangementClipBlock(
            clipId: 'm25_clip_alpha',
            trackId: trackId,
            label: 'Alpha Hook',
            startBeat: 0.0,
            lengthBeats: 4.0,
            gainDb: 4.5,
            fadeInBeats: 2.0,
            fadeOutBeats: 1.5,
            notes: const <NoteEntry>[
              NoteEntry(
                id: NoteId(1),
                pitch: 60,
                start: Beat(0.0),
                duration: Beat(1.5),
                velocity: 118,
              ),
              NoteEntry(
                id: NoteId(2),
                pitch: 67,
                start: Beat(2.0),
                duration: Beat(0.5),
                velocity: 48,
              ),
            ],
          );
          final clipB = ArrangementClipBlock(
            clipId: 'm25_clip_beta',
            trackId: trackId,
            label: 'Beta Clean Zero',
            startBeat: 4.0,
            lengthBeats: 8.0,
            gainDb: 0.0,
            fadeInBeats: 0.0,
            fadeOutBeats: 0.5,
            notes: const <NoteEntry>[
              NoteEntry(
                id: NoteId(3),
                pitch: 55,
                start: Beat(0.0),
                duration: Beat(2.0),
                velocity: 72,
              ),
            ],
          );
          controller.arranger.insertClipBlock(clipA);
          controller.arranger.insertClipBlock(clipB);
          controller.selectArrangementClip(clipA.clipId, trackId: trackId);
          controller.dockingEngine.openRightDock(RightDockTab.inspector);

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: Align(
                  alignment: Alignment.centerRight,
                  child: LiveStudioRightInspector(
                    controller: controller,
                    width: 340.0,
                    initialTab: RightDockTab.inspector,
                    initialInspectorContext: 'clip',
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final inspectorState = tester.state<LiveStudioRightInspectorState>(
            find.byType(LiveStudioRightInspector),
          );

          // Clip A values must be active
          expect(find.text('Alpha Hook'), findsOneWidget);
          expect(inspectorState.clipGain, closeTo(4.5, 0.01));
          expect(inspectorState.clipFadeIn, closeTo(2.0, 0.01));
          expect(inspectorState.clipFadeOut, closeTo(1.5, 0.01));
          expect(find.text('4.5 dB'), findsOneWidget);
          expect(find.text('2.0 beats'), findsOneWidget);
          expect(find.text('1.5 beats'), findsOneWidget);

          // Switch selection to Clip B (which has 0.0 dB gain and 0.0 beats fadeIn!)
          controller.selectArrangementClip(clipB.clipId, trackId: trackId);
          await tester.pumpAndSettle();

          // Zero state bleed from Clip A onto Clip B!
          expect(find.text('Beta Clean Zero'), findsOneWidget);
          expect(inspectorState.clipGain, closeTo(0.0, 0.01));
          expect(inspectorState.clipFadeIn, closeTo(0.0, 0.01));
          expect(inspectorState.clipFadeOut, closeTo(0.5, 0.01));
          expect(inspectorState.clipTranspose, closeTo(0.0, 0.01));
          expect(find.text('0.0 dB'), findsOneWidget);
          expect(find.text('0.5 beats'), findsOneWidget);

          // Switch back to Clip A and verify Note context step switching re-seeds velocity/duration
          controller.selectArrangementClip(clipA.clipId, trackId: trackId);
          await tester.pumpAndSettle();
          final activeSeq = controller.activeMelodicSequence;
          if (activeSeq != null && activeSeq.steps.length >= 2) {
            controller.updatePianoRollStep(
              seqIndex: activeSeq.sequenceIndex,
              stepIndex: 0,
              noteNames: const <String>['C4'],
              velocity: 0.92,
              durationSteps: 2.0,
              probability: 0.85,
            );
            controller.updatePianoRollStep(
              seqIndex: activeSeq.sequenceIndex,
              stepIndex: 1,
              noteNames: const <String>['G4'],
              velocity: 0.38,
              durationSteps: 1.0,
              probability: 0.50,
            );
          }
          inspectorState.selectInspectorContext('note');
          await tester.pumpAndSettle();

          inspectorState.selectNoteStepIndex(0);
          await tester.pumpAndSettle();
          final step0Vel = inspectorState.noteVelocity;

          inspectorState.selectNoteStepIndex(1);
          await tester.pumpAndSettle();
          final step1Vel = inspectorState.noteVelocity;
          expect(inspectorState.selectedNoteStepIndex, equals(1));
          expect(inspectorState.noteVelocitySpread, equals(0.0));
          expect(step0Vel, isNot(closeTo(step1Vel, 5.0)));

          // Switch to History tab, save named bookmark snapshot at bpm: 138, mutate to bpm: 94,
          // tap the bookmark chip, and verify restoreJjSnapshot restores bpm: 138 WITHOUT redundant checkout(bookmarkName)!
          controller.loadScript(
            'bpm: 138\nlead = Saw()\n#intro 4.bars {\n    lead [c4 _ e4 _]\n}\n',
            quantized: false,
          );
          controller.saveJjSnapshot('m25_bm_alpha');
          controller.loadScript(
            'bpm: 94\nlead = Saw()\n#intro 4.bars {\n    lead [g3 _ a3 _]\n}\n',
            quantized: false,
          );
          expect(controller.sourceCode, contains('bpm: 94'));

          inspectorState.selectTab(RightDockTab.history);
          await tester.pumpAndSettle();

          final chipFinder = find.byKey(
            const Key('history_bookmark_chip_m25_bm_alpha'),
          );
          expect(chipFinder, findsOneWidget);
          await tester.ensureVisible(chipFinder);
          final logStartIdx = controller.studioEventLog.length;
          await tester.tap(chipFinder);
          await tester.pumpAndSettle();

          expect(controller.sourceCode, contains('bpm: 138'));
          final newEvents =
              controller.studioEventLog.skip(logStartIdx).toList();
          final redundantBookmarkCheckout = newEvents.where(
            (Map<String, dynamic> e) =>
                e['event_kind'] == 'jj_checkout' &&
                e['revision'] == 'm25_bm_alpha',
          );
          expect(redundantBookmarkCheckout, isEmpty);
        },
      );

      testWidgets(
        '5. Mobile More sheet guards AI Co-Producer open idempotently and opens PresetBrowserDialog without toggling Left Browser',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(390, 844);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(tester.view.resetPhysicalSize);
          addTearDown(tester.view.resetDevicePixelRatio);

          final controller = await _createInitializedController();
          addTearDown(controller.dispose);

          await tester.pumpWidget(LiveStudioAppShell(controller: controller));
          await tester.pump(const Duration(milliseconds: 150));

          // Pre-open coProducerDrawerOpen = true to prove tapping AI Co-Producer in Mobile More sheet NEVER closes it
          if (!controller.coProducerDrawerOpen) {
            controller.toggleCoProducerDrawer();
          }
          expect(controller.coProducerDrawerOpen, isTrue);

          final moreBtn = find.byKey(const Key('mobile_app_bar_more_button'));
          expect(moreBtn, findsOneWidget);
          await tester.ensureVisible(moreBtn);
          await tester.pump(const Duration(milliseconds: 50));
          await tester.tap(moreBtn);
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 350));

          final aiItem = find.byKey(const Key('mobile_more_sheet_ai'));
          expect(aiItem, findsOneWidget);
          await tester.ensureVisible(aiItem);
          await tester.tap(aiItem);
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 350));

          expect(controller.coProducerDrawerOpen, isTrue);

          Navigator.of(tester.element(find.byType(Scaffold).first)).pop();
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 350));

          final leftVisibleBefore = controller.leftBrowserVisible;
          final leftCollapsedBefore = controller.dockingEngine.isLeftCollapsed;

          await tester.ensureVisible(moreBtn);
          await tester.pump(const Duration(milliseconds: 50));
          await tester.tap(moreBtn);
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 350));

          final presetsItem = find.byKey(
            const Key('mobile_more_sheet_presets'),
          );
          expect(presetsItem, findsOneWidget);
          await tester.ensureVisible(presetsItem);
          await tester.tap(presetsItem);
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 350));

          expect(find.byType(PresetBrowserDialog), findsOneWidget);
          expect(controller.leftBrowserVisible, equals(leftVisibleBefore));
          expect(
            controller.dockingEngine.isLeftCollapsed,
            equals(leftCollapsedBefore),
          );
        },
      );
    },
  );
}
