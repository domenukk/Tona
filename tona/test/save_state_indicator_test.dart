import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/live_arranger/presentation/widgets/save_state_indicator.dart';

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

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('SaveState & Offline Sync Indicator Tests (§MC.9)', () {
    testWidgets('test_mount_save_state_indicator_in_live_studio_app', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, embedMode: false),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();

      expect(find.byKey(SaveStateKeys.indicatorPill), findsOneWidget);
    });

    testWidgets('test_transitions_saving_to_saved_local_to_synced', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              child: SaveStateIndicator(controller: controller),
            ),
          ),
        ),
      );
      await tester.pump();

      controller.updateSaveState(const SaveState.saving());
      await tester.pump();
      expect(find.byKey(SaveStateKeys.spinner), findsOneWidget);
      expect(find.text('Saving…'), findsOneWidget);

      controller.updateSaveState(const SaveState.savedLocal(rev: 2));
      await tester.pump();
      expect(find.byKey(SaveStateKeys.checkIcon), findsOneWidget);
      expect(find.text('Saved locally'), findsOneWidget);

      controller.updateSaveState(const SaveState.synced(rev: 2, peers: 2));
      await tester.pump();
      expect(find.byKey(SaveStateKeys.checkIcon), findsOneWidget);
      expect(find.text('Synced · rev 2'), findsOneWidget);
      expect(find.byKey(SaveStateKeys.peerBadge), findsOneWidget);
      expect(find.text('2 peers'), findsOneWidget);
    });

    testWidgets('test_transitions_synced_to_offline_pending_to_synced', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              child: SaveStateIndicator(controller: controller),
            ),
          ),
        ),
      );
      await tester.pump();

      controller.updateSaveState(const SaveState.synced(rev: 1, peers: 1));
      await tester.pump();
      expect(find.byKey(SaveStateKeys.checkIcon), findsOneWidget);

      controller.updateSaveState(
        const SaveState.offlinePending(rev: 3, outboxCount: 4),
      );
      await tester.pump();
      expect(find.byKey(SaveStateKeys.amberBadge), findsOneWidget);
      expect(find.text('Offline · 4 edits saved locally'), findsOneWidget);

      controller.updateSaveState(const SaveState.synced(rev: 3, peers: 1));
      await tester.pump();
      expect(find.byKey(SaveStateKeys.checkIcon), findsOneWidget);
      expect(find.text('Synced · rev 3'), findsOneWidget);
      expect(find.byKey(SaveStateKeys.amberBadge), findsNothing);
    });

    testWidgets('test_error_state_shows_red_alert_retry_and_export_buttons', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              child: SaveStateIndicator(controller: controller),
            ),
          ),
        ),
      );
      await tester.pump();

      controller.updateSaveState(
        const SaveState.error(
          message: 'Disk quota exceeded',
          path: '/wal/store',
        ),
      );
      await tester.pump();

      expect(find.byKey(SaveStateKeys.redAlertBadge), findsOneWidget);
      expect(find.text('Save Error: Disk quota exceeded'), findsOneWidget);
      expect(find.byKey(SaveStateKeys.retryButton), findsOneWidget);
      expect(find.byKey(SaveStateKeys.exportTonaButton), findsOneWidget);
    });

    testWidgets('test_retry_button_triggers_controller_retry_save', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              child: SaveStateIndicator(controller: controller),
            ),
          ),
        ),
      );
      await tester.pump();

      controller.updateSaveState(
        const SaveState.error(message: 'WAL lock timeout'),
      );
      await tester.pump();

      expect(find.byKey(SaveStateKeys.retryButton), findsOneWidget);
      await tester.tap(find.byKey(SaveStateKeys.retryButton));
      await tester.pump(const Duration(milliseconds: 350));

      expect(
        controller.saveState is SaveStateSaving ||
            controller.saveState is SaveStateSavedLocal ||
            controller.saveState is SaveStateOfflinePending,
        isTrue,
      );
    });

    testWidgets('test_export_tona_button_triggers_export', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              child: SaveStateIndicator(controller: controller),
            ),
          ),
        ),
      );
      await tester.pump();

      controller.updateSaveState(
        const SaveState.error(message: 'WAL corruption'),
      );
      await tester.pump();

      expect(find.byKey(SaveStateKeys.exportTonaButton), findsOneWidget);
      await tester.tap(find.byKey(SaveStateKeys.exportTonaButton));
      await tester.pump(const Duration(milliseconds: 350));

      expect(controller.lastStatusBanner, contains('.tona'));
    });

    testWidgets('test_popover_dialog_displays_storage_details_and_actions', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              child: SaveStateIndicator(controller: controller),
            ),
          ),
        ),
      );
      await tester.pump();

      controller.updateSaveState(
        const SaveState.offlinePending(rev: 42, outboxCount: 5),
      );
      await tester.pump();

      await tester.tap(find.byKey(SaveStateKeys.indicatorPill));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();

      expect(find.byKey(SaveStateKeys.popover), findsOneWidget);
      expect(find.text('Persistence & Offline Sync'), findsOneWidget);
      expect(find.text('rev 42'), findsOneWidget);
      expect(find.text('5 ops'), findsOneWidget);
      expect(find.text(controller.storageBackend), findsOneWidget);
      expect(find.byKey(SaveStateKeys.popoverSyncButton), findsOneWidget);
      expect(find.byKey(SaveStateKeys.popoverExportButton), findsOneWidget);
      expect(find.byKey(SaveStateKeys.popoverCloseButton), findsOneWidget);

      await tester.tap(find.byKey(SaveStateKeys.popoverExportButton));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();

      expect(find.byKey(SaveStateKeys.popover), findsNothing);
      expect(controller.lastStatusBanner, contains('.tona'));
    });

    testWidgets(
      'test_server_envelope_save_status_and_workspace_slice_reactive_update',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: StudioThemeData.nordicObsidian,
                child: SaveStateIndicator(controller: controller),
              ),
            ),
          ),
        );
        await tester.pump();

        controller.handleServerEnvelope(
          const ServerEnvelopeSaveStatusChanged(
            status: SaveStatusOfflinePending(rev: Rev(10), outboxCount: 7),
          ),
        );
        await tester.pump();

        expect(
          controller.saveState,
          equals(const SaveState.offlinePending(rev: 10, outboxCount: 7)),
        );
        expect(find.byKey(SaveStateKeys.amberBadge), findsOneWidget);
        expect(find.text('Offline · 7 edits saved locally'), findsOneWidget);

        controller.handleServerEnvelope(
          const ServerEnvelopeSaveStatusChanged(
            status: SaveStatusSynced(rev: Rev(11), peerCount: 3),
          ),
        );
        await tester.pump();

        expect(
          controller.saveState,
          equals(const SaveState.synced(rev: 11, peers: 3)),
        );
        expect(find.byKey(SaveStateKeys.checkIcon), findsOneWidget);
        expect(find.text('Synced · rev 11'), findsOneWidget);
        expect(find.text('3 peers'), findsOneWidget);

        controller.handleServerEnvelope(
          const ServerEnvelopeStateDelta(
            delta: StateDelta(
              rev: Rev(12),
              changedSlices: <StudioSlice>[
                WorkspaceSlice(
                  sliceVersion: SliceVersion(1),
                  codeText: 'bpm: 128\n',
                  activeFile: 'main.tona',
                  saveState: SaveStatusSavedLocal(localOpsCount: 0),
                ),
              ],
            ),
          ),
        );
        await tester.pump();

        expect(
          controller.saveState,
          equals(const SaveState.savedLocal(rev: 12)),
        );
        expect(find.byKey(SaveStateKeys.checkIcon), findsOneWidget);
        expect(find.text('Saved locally'), findsOneWidget);
      },
    );

    testWidgets(
      'Gate R (M11.1): Compact SaveStateIndicator renders visible text and peer badge with non-zero size (no SizedBox.shrink)',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: StudioThemeData.nordicObsidian,
                child: SaveStateIndicator(
                  controller: controller,
                  compact: true,
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        controller.updateSaveState(const SaveState.savedLocal(rev: 2));
        await tester.pump();
        expect(
          tester.getSize(find.text('Saved locally')).width,
          greaterThan(0.0),
        );

        controller.updateSaveState(const SaveState.synced(rev: 42, peers: 1));
        await tester.pump();
        expect(
          tester.getSize(find.text('Synced · rev 42')).width,
          greaterThan(0.0),
        );
        expect(
          tester.getSize(find.byKey(SaveStateKeys.peerBadge)).width,
          greaterThan(0.0),
        );
      },
    );
  });
}
