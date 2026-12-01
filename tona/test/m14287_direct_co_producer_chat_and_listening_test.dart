import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';

final String? _kScreenshotsDir = Platform.environment['TONA_SCREENSHOT_DIR'];

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m14287_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void _assertTabularBadgeContainer(
  WidgetTester tester,
  Finder containerFinder, {
  required String label,
  double? maxWidth,
  bool expectTextTabular = true,
}) {
  expect(containerFinder, findsWidgets, reason: 'Expected $label badge');
  for (final element in containerFinder.evaluate()) {
    final container = element.widget as Container;
    final decoration = container.decoration as BoxDecoration?;
    expect(decoration, isNotNull, reason: '$label must have BoxDecoration');
    final border = decoration!.border as Border?;
    expect(border, isNotNull, reason: '$label must have a hairline Border');
    expect(
      border!.top.width,
      closeTo(0.8, 1e-3),
      reason: '$label must have 0.8px hairline border width',
    );

    final instanceFinder = find.byElementPredicate(
      (Element cand) => identical(cand, element),
    );
    final centerFinder = find.descendant(
      of: instanceFinder,
      matching: find.byWidgetPredicate(
        (Widget w) => w is Center && w.widthFactor == 1.0,
      ),
    );
    expect(
      centerFinder,
      findsWidgets,
      reason: '$label must wrap content in Center(widthFactor: 1.0)',
    );

    if (maxWidth != null) {
      final size = tester.getSize(instanceFinder);
      expect(
        size.width,
        lessThanOrEqualTo(maxWidth),
        reason:
            '$label width (${size.width}) must be shrink-wrapped <= $maxWidth',
      );
    }

    if (expectTextTabular) {
      final textFinder = find.descendant(
        of: instanceFinder,
        matching: find.byType(Text),
      );
      expect(
        textFinder,
        findsWidgets,
        reason: '$label must contain a Text child',
      );
      final textWidget = tester.widget<Text>(textFinder.first);
      final features = textWidget.style?.fontFeatures ?? const <FontFeature>[];
      expect(
        features.contains(const FontFeature.tabularFigures()),
        isTrue,
        reason: '$label TextStyle must include FontFeature.tabularFigures()',
      );
    }
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    if (_kScreenshotsDir != null && _kScreenshotsDir!.isNotEmpty) {
      Directory(_kScreenshotsDir!).createSync(recursive: true);
    }
    await loadRealTestFonts();
  });

  testWidgets(
    'M14.287 Direct Co-Producer Chat: AiCoProducerDrawer renders simplified single-input drawer, co_producer_ready_card with tabular figures context badge, and eliminates style mutator, mode pills, and quick prompts',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('ready'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: ThemeData.dark(useMaterial3: true),
          home: Scaffold(
            backgroundColor: AppConstants.workbenchBackground,
            body: RepaintBoundary(
              key: const Key('m14287_surface_01'),
              child: SizedBox(
                width: 1280.0,
                height: 800.0,
                child: Row(
                  children: <Widget>[
                    Expanded(
                      child: CenterPrimaryWorkspace(controller: controller),
                    ),
                    AiCoProducerDrawer(controller: controller),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 250));

      expect(find.byKey(AppConstants.coProducerDrawerKey), findsOneWidget);
      expect(
        find.byKey(const Key('co_producer_drawer_title_badge')),
        findsOneWidget,
      );
      expect(find.byKey(const Key('co_producer_ready_card')), findsOneWidget);
      expect(
        find.byKey(const Key('ai_coproducer_header_badge')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('co_producer_ready_desc_badge')),
        findsOneWidget,
      );
      _assertTabularBadgeContainer(
        tester,
        find.byKey(const Key('co_producer_active_context_badge')),
        label: 'co_producer_active_context_badge',
      );
      expect(find.byKey(AppConstants.coProducerPromptFieldKey), findsOneWidget);
      expect(find.byKey(AppConstants.coProducerSendButtonKey), findsOneWidget);

      expect(find.byKey(const Key('agent_style_mutator_card')), findsNothing);
      expect(
        find.byKey(const Key('agent_toggle_style_mutator_pill')),
        findsNothing,
      );
      expect(
        find.byKey(const Key('agent_toggle_style_mutator_badge')),
        findsNothing,
      );
      expect(find.byKey(const Key('agent_mode_pill_Compose')), findsNothing);
      expect(
        find.byKey(const Key('agent_mode_pill_SoundDesign')),
        findsNothing,
      );
      expect(find.byKey(const Key('agent_mode_pill_MixMaster')), findsNothing);
      expect(find.byKey(const Key('agent_quick_prompt_0')), findsNothing);
      expect(find.byKey(const Key('agent_quick_prompt_1')), findsNothing);
      expect(find.byKey(const Key('agent_quick_prompt_2')), findsNothing);
      expect(find.byType(ProposedAgentDiffCard), findsNothing);
      expect(find.byKey(const Key('m14287_surface_01')), findsOneWidget);

      if (_kScreenshotsDir != null && _kScreenshotsDir!.isNotEmpty) {
        await expectLater(
          find.byKey(const Key('m14287_surface_01')),
          matchesGoldenFile(
            '$_kScreenshotsDir/iter217_01_simplified_co_producer_drawer_ready.png',
          ),
        );
      }
    },
  );

  testWidgets(
    'M14.287 Direct Co-Producer Chat: Ingest agent_reply with edit_workspace_file and listen_workspace_audio tool traces updates sourceCode immediately and renders tabular turn badges without diff staging',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('trace'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      const prompt = 'Add an Acid 303 bassline in scale';
      final result = controller.ingestAgentBridgeResponse(<String, dynamic>{
        'type': 'agent_reply',
        'reply':
            'Synthesized 303 acid line via edit_workspace_file and validated frequency response with listen_workspace_audio.',
        'model': 'flm-agent-v2',
        'proposed_code':
            '${controller.sourceCode}\nacid = PolySynth(waveform: #saw, cutoff: 840hz, resonance: 0.88)\n',
        'tool_trace': <Map<String, dynamic>>[
          <String, dynamic>{
            'tool_name': 'edit_workspace_file',
            'arguments_json': '{"path": "main.tona"}',
          },
          <String, dynamic>{
            'tool_name': 'listen_workspace_audio',
            'arguments_json': '{"duration_ms": 2500}',
          },
        ],
      }, prompt: prompt);

      expect(result.isError, isFalse);
      expect(result.proposedPatches, hasLength(1));
      expect(
        controller.stagedAgentPatches.single.formattedSource,
        contains('acid = PolySynth'),
      );

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: ThemeData.dark(useMaterial3: true),
          home: Scaffold(
            backgroundColor: AppConstants.workbenchBackground,
            body: RepaintBoundary(
              key: const Key('m14287_surface_02'),
              child: SizedBox(
                width: 1280.0,
                height: 800.0,
                child: Row(
                  children: <Widget>[
                    Expanded(
                      child: CenterPrimaryWorkspace(controller: controller),
                    ),
                    AiCoProducerDrawer(controller: controller),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 250));

      expect(find.byKey(const Key('co_producer_ready_card')), findsNothing);
      expect(
        find.byKey(Key('agent_turn_card_${prompt.hashCode}')),
        findsOneWidget,
      );
      _assertTabularBadgeContainer(
        tester,
        find.byKey(Key('agent_turn_prompt_badge_${prompt.hashCode}')),
        label: 'agent_turn_prompt_badge',
      );
      _assertTabularBadgeContainer(
        tester,
        find.byKey(Key('agent_turn_model_badge_${prompt.hashCode}')),
        label: 'agent_turn_model_badge',
      );
      expect(
        find.byKey(Key('agent_turn_reply_badge_${prompt.hashCode}')),
        findsOneWidget,
      );
      _assertTabularBadgeContainer(
        tester,
        find.byKey(
          Key('agent_turn_trace_badge_${prompt.hashCode}_edit_workspace_file'),
        ),
        label: 'agent_turn_trace_badge_edit_workspace_file',
      );
      _assertTabularBadgeContainer(
        tester,
        find.byKey(
          Key(
            'agent_turn_trace_badge_${prompt.hashCode}_listen_workspace_audio',
          ),
        ),
        label: 'agent_turn_trace_badge_listen_workspace_audio',
      );

      expect(find.text(prompt), findsOneWidget);
      expect(find.text('flm-agent-v2'), findsOneWidget);
      expect(find.byType(ProposedAgentDiffCard), findsOneWidget);
      expect(find.byKey(const Key('m14287_surface_02')), findsOneWidget);

      if (_kScreenshotsDir != null && _kScreenshotsDir!.isNotEmpty) {
        await expectLater(
          find.byKey(const Key('m14287_surface_02')),
          matchesGoldenFile(
            '$_kScreenshotsDir/iter217_02_co_producer_direct_edit_and_listen_trace.png',
          ),
        );
      }

      controller.applyAgentPatch(result.proposedPatches.single);
      await tester.pump(const Duration(milliseconds: 50));
      expect(controller.sourceCode, contains('acid = PolySynth'));
    },
  );
}
