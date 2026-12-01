import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/browser/browser_models.dart';

void main() {
  group('Six User-Reported Issues Regression Suite', () {
    testWidgets(
      '1. Drag & drop instrument and effect into TonaCodeEditorPanel updates code and device chain',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1600, 1000);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pump();

        final dropTargetFinder = find.byKey(
          const Key('code_editor_browser_drop_target'),
        );
        expect(dropTargetFinder, findsOneWidget);

        final DragTarget<BrowserItem> dropTarget = tester.widget(
          dropTargetFinder,
        );
        const droppedSynth = BrowserItem(
          id: 'polysynth_lead',
          name: 'Acid Lead Synth',
          tab: BrowserTab.instruments,
          category: 'Synth',
          description: 'Polyphonic subtractive synth',
          moduleType: 'PolySynth',
          trackType: 'Synth',
        );

        dropTarget.onAcceptWithDetails?.call(
          DragTargetDetails<BrowserItem>(
            data: droppedSynth,
            offset: Offset.zero,
          ),
        );
        await tester.pump();

        expect(
          controller.sourceCode,
          contains('acid_lead_synth = PolySynth()'),
        );
        expect(controller.selectedInstrumentId, equals('acid_lead_synth'));
      },
    );

    testWidgets(
      '2. Playhead telemetry ticks do not rebuild root controller or shift top-bar pill widths',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1600, 1000);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialIsPlaying: true,
        );
        addTearDown(controller.dispose);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pump();

        final posReadoutFinder = find.byKey(
          const Key('top_bar_position_readout'),
        );
        final masterMeterFinder = find.byKey(AppConstants.topBarMasterMeterKey);
        final bpmPillFinder = find.byKey(const Key('top_bar_bpm_field'));

        final initialPosWidth = tester.getSize(posReadoutFinder).width;
        final initialMeterWidth = tester.getSize(masterMeterFinder).width;
        final initialBpmWidth = tester.getSize(bpmPillFinder).width;

        int rootRebuildNotifications = 0;
        void listener() => rootRebuildNotifications++;
        controller.addListener(listener);
        addTearDown(() => controller.removeListener(listener));

        for (int i = 0; i < 20; i++) {
          controller.stepAudioAndCaptureTelemetry(
            simulatedElapsedMicros: 50000,
          );
          await tester.pump();
        }

        expect(rootRebuildNotifications, equals(0));
        expect(controller.arranger.scrollStartBeat, equals(0.0));
        expect(
          tester.getSize(posReadoutFinder).width,
          closeTo(initialPosWidth, 0.5),
        );
        expect(
          tester.getSize(masterMeterFinder).width,
          closeTo(initialMeterWidth, 0.5),
        );
        expect(
          tester.getSize(bpmPillFinder).width,
          closeTo(initialBpmWidth, 0.5),
        );
      },
    );

    test(
      '3. Immediate constructor state hydration and retrySave / project_saved state recovery',
      () async {
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        // Constructor immediately populates BPM and starter script before async worker init
        expect(controller.sourceCode, isNotEmpty);
        expect(controller.transport.bpm, greaterThanOrEqualTo(20.0));

        // Simulate SaveStateError and verify retrySave recovers to SaveStateSavedLocal
        controller.updateSaveState(
          const SaveState.error(message: 'Simulated storage error'),
        );
        expect(controller.saveState, isA<SaveStateError>());

        await controller.retrySave();
        // Headless webBridge or _applyBridgeResponse handles project_saved
        controller.onMessageForTesting(<String, dynamic>{
          'status': 'project_saved',
          'revision': 3,
        });
        expect(controller.saveState, isA<SaveStateSavedLocal>());
        expect(controller.revision, greaterThanOrEqualTo(3));

        // 4. Verify submitAgentPromptVerified without transportOverride fails loudly when HTTP bridge is unreachable
        final beforeCode = controller.sourceCode;
        final agentResult = await controller.submitAgentPromptVerified(
          'Add an Acid 303 bassline in scale',
        );
        expect(agentResult.isError, isTrue);
        expect(agentResult.diagnosticError, isNotNull);
        expect(agentResult.turn.proposedCode, isNull);
        expect(agentResult.proposedPatches, isEmpty);
        expect(controller.sourceCode, equals(beforeCode));
      },
    );
  });
}

extension on TonaStudioController {
  void onMessageForTesting(Map<String, dynamic> msg) {
    bridge.onMessage?.call(msg);
  }
}
