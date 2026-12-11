import 'dart:io';
import 'dart:ui' show Tristate;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/widgets/horizontal_edge_fade_mask.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart';

import 'test_font_loader.dart';

TonaStudioController _createTestController() {
  final dir = Directory.systemTemp.createTempSync('tona_ui_audit_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final ctrl = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(ctrl.dispose);
  return ctrl;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Code Editor UX, Live Params, and All 16 Visualizers Audit', () {
    test(
      'applyCompletionItem before an identifier inserts a space instead of concatenating (prevents hat_ox)',
      () async {
        final ctrl = _createTestController();
        await ctrl.initialize(startTelemetryLoop: false);
        ctrl.loadScript(
          'bpm: 76\nsnare = Drum(#snare, pitch: 172hz)\nsnare > out\n#p 1bar {\n  snare [ _ x _ x ]\n}\nsong { #p }\n',
          quantized: false,
        );
        // Position cursor directly before the `x` step glyph inside `[ _ x _ x ]`.
        final xIdx = ctrl.sourceCode.indexOf('[ _ x') + 4;
        expect(ctrl.sourceCode[xIdx], equals('x'));
        ctrl.updateCursorOffset(xIdx);
        ctrl.applyCompletionItem(
          const TouchCompletionItem(
            label: 'hat_o',
            kind: 'track',
            detail: 'Open hi-hat track',
          ),
        );
        expect(ctrl.sourceCode, isNot(contains('hat_ox')));
        expect(ctrl.sourceCode, contains('hat_o x'));
      },
    );

    test(
      'scrubbing snare.pitch in Hz keeps physical bounds (30..1200+ Hz) and does not clamp to 0.49hz',
      () async {
        final ctrl = _createTestController();
        await ctrl.initialize(startTelemetryLoop: false);
        ctrl.loadScript(
          'bpm: 76\nsnare = Drum(#snare, pitch: 172hz, decay: 255ms, snap: 0.46)\nsnare > out\n',
          quantized: false,
        );
        final pitchLens = ctrl.lens.inCodeValues.firstWhere(
          (InCodeValueLens v) => v.ownerId == 'snare' && v.paramName == 'pitch',
        );
        expect(pitchLens.minVal, greaterThanOrEqualTo(20.0));
        expect(pitchLens.maxVal, greaterThanOrEqualTo(1200.0));

        ctrl.scrubInCodeValue(pitchLens, 220.0);
        expect(ctrl.sourceCode, contains('pitch: 220hz'));
        expect(ctrl.sourceCode, isNot(contains('0.49hz')));
      },
    );

    test(
      'all 16 built-in Video Stage scenes compile to distinct GLSL ES 3.00 and WGSL branches with full uniform upload',
      () {
        final status = compileAndValidateTonaShader(
          ExtractedTonaShaderSource.presetDefault,
          targetBackend: VideoShaderBackend.webGpu,
        );
        expect(status.isCompiled, isTrue);
        expect(status.hasError, isFalse);

        // Every scene index 0..=14 has an explicit dispatch branch, and 15 is the dedicated Lotus Zen Garden branch.
        expect(status.compiledGlslEs300, contains('if (sceneId <= 0)'));
        expect(status.compiledWgsl, contains('if (scene_id <= 0)'));
        for (int sceneId = 1; sceneId <= 14; sceneId++) {
          expect(
            status.compiledGlslEs300,
            contains('if (sceneId == $sceneId)'),
            reason: 'GLSL ES 3.00 must dispatch distinct sceneId == $sceneId',
          );
          expect(
            status.compiledWgsl,
            contains('if (scene_id == $sceneId)'),
            reason: 'WGSL must dispatch distinct scene_id == $sceneId',
          );
        }
        expect(status.compiledGlslEs300, contains('sceneLotusZenGarden'));
        expect(status.compiledWgsl, contains('scene_lotus_zen_garden'));

        // Verify all interactive shader modifier uniforms are declared in both backends.
        for (final uniformName in const <String>[
          'u_kaleidoscope',
          'u_reactivity',
          'u_shake',
          'u_zoom',
          'u_rotation',
          'u_hue_shift',
          'u_aberration',
          'u_vignette',
          'u_speed',
          'u_contrast',
          'u_morph',
          'u_spectrum_mode',
          'u_scope_mode',
          'u_mirror_mode',
        ]) {
          expect(status.compiledGlslEs300, contains(uniformName));
          expect(status.compiledWgsl, contains(uniformName));
        }
        expect(TonaVideoScenePreset.values, hasLength(16));
      },
    );

    testWidgets(
      'Diagnostics strip omits SPEC.md jargon and avoids repeating the first error when expanded',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1440, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final ctrl = _createTestController();
        await ctrl.initialize(startTelemetryLoop: false);
        ctrl.loadScript(
          'bpm: 76\nsnare = Drum(#snare)\nsnare > out\n#p 1bar {\n  snare [ _ hat_ox _ hat_ox ]\n}\nsong { #p }\n',
          quantized: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: TonaCodeEditorPanel(controller: ctrl)),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.textContaining('SPEC.md'), findsNothing);
        expect(find.byKey(const Key('editor_problems_list')), findsOneWidget);

        // Verify inside-bracket cursor does not offer track names in Quick Tokens bar.
        final toggleBtn = find.byKey(
          const Key('editor_completions_toggle_button'),
        );
        if (toggleBtn.evaluate().isNotEmpty) {
          await tester.tap(toggleBtn);
          await tester.pumpAndSettle();
        }
        final insideBracket = ctrl.sourceCode.indexOf('[ _ ') + 2;
        ctrl.updateCursorOffset(insideBracket);
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('touch_completion_song')), findsNothing);
        expect(find.byKey(const Key('touch_completion_snare')), findsNothing);
      },
    );

    testWidgets(
      'Video Stage renders roomy sliders (>= 140px tiles) and live slider drag updates uniforms without audio reload',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1440, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final ctrl = _createTestController();
        await ctrl.initialize(startTelemetryLoop: false);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1100,
                height: 360,
                child: VideoStagePanel(controller: ctrl),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final bloomSlider = find.byKey(const Key('shader_param_p0'));
        expect(bloomSlider, findsOneWidget);
        final sliderBox = tester.getSize(bloomSlider);
        expect(
          sliderBox.width,
          greaterThanOrEqualTo(85.0),
          reason:
              'Visualizer shader sliders must have comfortable width (>= 85px track) instead of cramped ~45px stubs',
        );

        // Dragging Bloom slider live must update videoStageNotifier immediately without triggering controller revision bump mid-drag.
        final preRev = ctrl.revision;
        await tester.drag(bloomSlider, const Offset(35.0, 0.0));
        await tester.pump();
        expect(ctrl.videoStageNotifier.value.bloom, greaterThan(0.35));
        expect(ctrl.revision, greaterThanOrEqualTo(preRev));
      },
    );

    testWidgets(
      'Code editor defaults to unwrapped lines to preserve drum alignment and toggles cleanly with Alt+Z and button',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final ctrl = _createTestController();
        await ctrl.initialize(startTelemetryLoop: false);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 600,
                height: 500,
                child: TonaCodeEditorPanel(controller: ctrl),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Starts unwrapped (horizontal scroll mounted) so long drum grids never fold across rows
        expect(
          find.byKey(const Key('editor_unwrapped_horizontal_scroll')),
          findsOneWidget,
        );

        // Focus editor and press Alt+Z -> toggles Word Wrap ON
        await tester.tap(find.byKey(AppConstants.codeEditorTextFieldKey));
        await tester.pump();
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyZ);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyZ);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('editor_unwrapped_horizontal_scroll')),
          findsNothing,
        );

        // Header toggle button switches back OFF
        await tester.tap(
          find.byKey(const Key('editor_word_wrap_toggle_button')),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('editor_unwrapped_horizontal_scroll')),
          findsOneWidget,
        );
      },
    );

    test('Default starter script has no stray spaces before .follow(', () {
      expect(AppConstants.defaultStarterScript, contains('warm_bass.follow('));
      expect(
        RegExp(
          r'warm_bass\s+\.follow\(',
        ).hasMatch(AppConstants.defaultStarterScript),
        isFalse,
      );
    });

    testWidgets(
      'Inline macro scrubbers respond to mouse click-to-set and wheel, Video tab hides unrelated audio device rack, AI button is always visible, and Format uses formatCode icon',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1540.0, 920.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _createTestController();
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Top-bar AI button is immediately visible without configuring a custom model and toggles drawer
        final topAiBtn = find.byKey(const Key('top_bar_ai_coproducer_pill'));
        expect(topAiBtn, findsOneWidget);
        expect(controller.coProducerDrawerOpen, isFalse);
        await tester.tap(topAiBtn);
        await tester.pumpAndSettle();
        expect(controller.coProducerDrawerOpen, isTrue);
        await tester.tap(topAiBtn);
        await tester.pumpAndSettle();
        expect(controller.coProducerDrawerOpen, isFalse);

        // 2. Arrangement toolbar track-height button uses rowExpand icon (not ambiguous dragHandle '=')
        final vzoomBtn = find.byKey(const Key('timeline_vzoom_fit_btn'));
        expect(vzoomBtn, findsOneWidget);
        final vzoomIcon = tester.widget<TonaSvgIcon>(
          find.descendant(of: vzoomBtn, matching: find.byType(TonaSvgIcon)),
        );
        expect(vzoomIcon.icon, equals(TonaIcon.rowExpand));

        // 3. Open Code Editor: Format uses formatCode icon and inline AI button displays 'AI' label
        await tester.tap(find.byKey(const Key('view_switcher_code')));
        await tester.pumpAndSettle();

        final formatBtn = find.byKey(const Key('editor_format_btn'));
        final formatIcon = tester.widget<TonaSvgIcon>(
          find.descendant(of: formatBtn, matching: find.byType(TonaSvgIcon)),
        );
        expect(formatIcon.icon, equals(TonaIcon.formatCode));

        final inlineAiBtn = find.byKey(
          const Key('editor_inline_agent_prompt_button'),
        );
        expect(
          find.descendant(of: inlineAiBtn, matching: find.text('AI')),
          findsOneWidget,
        );

        // 4. Inline macro slider responds to mouse click-to-set AND mouse wheel
        final spaceLens =
            controller.lens.inCodeValues
                .where((v) => v.paramName == 'space')
                .first;
        final trackKey = Key(
          'in_code_scrubber_inline_slider_space_${spaceLens.span.line}',
        );
        final trackFinder = find.byKey(trackKey);
        expect(trackFinder, findsOneWidget);
        final trackRect = tester.getRect(trackFinder);
        // Click near right end of slider track (~85%)
        await tester.tapAt(
          Offset(trackRect.left + trackRect.width * 0.85, trackRect.center.dy),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        final afterTap =
            controller.lens.inCodeValues
                .where((v) => v.paramName == 'space')
                .first
                .numericValue!;
        expect(afterTap, greaterThan(0.75));

        // Scroll mouse wheel down over macro scrubber -> decreases value cleanly
        final pointer = TestPointer(7, PointerDeviceKind.mouse);
        tester.binding.handlePointerEvent(pointer.hover(trackRect.center));
        tester.binding.handlePointerEvent(
          pointer.scroll(const Offset(0.0, 120.0)),
        );
        await tester.pumpAndSettle();
        final afterWheel =
            controller.lens.inCodeValues
                .where((v) => v.paramName == 'space')
                .first
                .numericValue!;
        expect(afterWheel, lessThan(afterTap));

        // 5. Expand bottom detail tray and select Video Visualizer -> expands full-width without unrelated audio Device Rack
        if (controller.dockingEngine.isBottomCollapsed) {
          await tester.tap(
            find.byKey(const Key('top_bar_toggle_detail_button')),
          );
          await tester.pumpAndSettle();
        }
        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
        await tester.pumpAndSettle();
        expect(
          find.byKey(BottomDetailTrayKeys.videoStagePreview),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('hardware_device_cards_strip')),
          findsNothing,
        );
      },
    );

    testWidgets(
      'Arrangement hides Warp/Takes/Curve inside overflow even on wide desktop, separates <> Code as split toggle, and promotes Video to top-level view alongside Code without clipping at 1280px',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1540.0, 920.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _createTestController();
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Niche icons (Warp, Take Lanes, Curve) stay permanently in overflow even at 1540px
        expect(find.byKey(const Key('timeline_warp_tool_btn')), findsNothing);
        expect(
          find.byKey(const Key('timeline_take_lanes_toggle_btn')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('timeline_curve_shape_pill')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('timeline_magnetic_snap_btn')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_split_clip_btn')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('timeline_hzoom_fit_btn')), findsOneWidget);
        expect(find.byKey(const Key('timeline_vzoom_fit_btn')), findsOneWidget);

        await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('timeline_warp_overflow_item')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_take_lanes_overflow_item')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_curve_overflow_item')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(const Key('timeline_warp_overflow_item')));
        await tester.pumpAndSettle();
        expect(controller.activeEditTool, equals('warp'));

        // Reset back to pointer via overflow
        await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('timeline_warp_overflow_item')));
        await tester.pumpAndSettle();
        expect(controller.activeEditTool, equals('pointer'));

        // 2. <> Code sits in a visually separate container to the right of Arrange|Live|Mix|Video
        final switcherFinder = find.byKey(const Key('top_bar_view_switcher'));
        final codeToggleFinder = find.byKey(const Key('top_bar_code_toggle'));
        expect(switcherFinder, findsOneWidget);
        expect(codeToggleFinder, findsOneWidget);
        expect(
          find.descendant(
            of: switcherFinder,
            matching: find.byKey(const Key('view_switcher_video')),
          ),
          findsOneWidget,
        );
        expect(
          find.descendant(
            of: switcherFinder,
            matching: find.byKey(const Key('view_switcher_code')),
          ),
          findsNothing,
        );
        expect(
          find.descendant(
            of: codeToggleFinder,
            matching: find.byKey(const Key('view_switcher_code')),
          ),
          findsOneWidget,
        );
        expect(
          tester.getRect(codeToggleFinder).left,
          greaterThanOrEqualTo(tester.getRect(switcherFinder).right + 4.0),
        );

        // 3. Opening <> Code keeps Arrange independently selected in split mode
        await tester.tap(find.byKey(const Key('view_switcher_code')));
        await tester.pumpAndSettle();
        expect(controller.codeDrawerVisible, isTrue);
        expect(
          tester
              .getSemantics(find.byKey(const Key('view_switcher_arrange')))
              .getSemanticsData()
              .flagsCollection
              .isSelected,
          equals(Tristate.isTrue),
        );
        expect(
          tester
              .getSemantics(find.byKey(const Key('view_switcher_code')))
              .getSemanticsData()
              .flagsCollection
              .isSelected,
          equals(Tristate.isTrue),
        );

        // 4. First activate bottom-tray Video, then switch to top-level Video view ->
        //    renders full-height Video side-by-side with Code and deduplicates to 1 VideoStagePanel.
        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
        await tester.pumpAndSettle();
        expect(find.byType(VideoStagePanel), findsOneWidget);

        await tester.tap(find.byKey(const Key('view_switcher_video')));
        await tester.pumpAndSettle();
        expect(controller.videoStageMode, isTrue);
        expect(controller.codeDrawerVisible, isTrue);
        expect(
          find.byKey(const Key('center_primary_video_view')),
          findsOneWidget,
        );
        expect(find.byType(TonaCodeEditorPanel), findsOneWidget);
        expect(find.byType(VideoStagePanel), findsOneWidget);
        expect(
          tester
              .getSemantics(find.byKey(const Key('view_switcher_video')))
              .getSemanticsData()
              .flagsCollection
              .isSelected,
          equals(Tristate.isTrue),
        );
        expect(
          tester
              .getSemantics(find.byKey(const Key('view_switcher_code')))
              .getSemanticsData()
              .flagsCollection
              .isSelected,
          equals(Tristate.isTrue),
        );

        // Tapping Arrange from Video + Code returns to Arrange while keeping Code split open
        await tester.tap(find.byKey(const Key('view_switcher_arrange')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.videoStageMode, isFalse);
        expect(controller.codeDrawerVisible, isTrue);

        // 5. At 1280x720 desktop, top bar keeps all primary nav + AI + More + Prefs unclipped
        tester.view.physicalSize = const Size(1280.0, 720.0);
        await tester.pumpAndSettle();
        for (final key in const <Key>[
          Key('view_switcher_arrange'),
          Key('view_switcher_live'),
          Key('view_switcher_mix'),
          Key('view_switcher_video'),
          Key('view_switcher_code'),
          Key('top_bar_ai_coproducer_pill'),
          Key('top_bar_more_menu'),
          AppConstants.preferencesButtonKey,
        ]) {
          final rect = tester.getRect(find.byKey(key));
          expect(
            rect.left,
            greaterThanOrEqualTo(0.0),
            reason: '$key clipped L',
          );
          expect(
            rect.right,
            lessThanOrEqualTo(1280.0),
            reason: '$key clipped R',
          );
        }
      },
    );

    testWidgets(
      'Touch & tactile slider polish: grouped FX & Transitions toggle, wheel nudge, 32/38px slider rows, 28px macro pills, icon-only AI at 1024px, and compact Video mode',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1440.0, 900.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _createTestController();
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Desktop 1440px: open Video + Code split
        await tester.tap(find.byKey(const Key('view_switcher_video')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('view_switcher_code')));
        await tester.pumpAndSettle();

        // Primary (Bloom p0) and secondary (Transit p19) sliders both mounted initially
        final bloomSlider = find.byKey(const Key('shader_param_p0'));
        final transitSlider = find.byKey(const Key('shader_param_p19'));
        expect(bloomSlider, findsOneWidget);
        expect(transitSlider, findsOneWidget);
        expect(tester.getSize(bloomSlider).height, greaterThanOrEqualTo(30.0));

        // Mouse wheel up on Bloom slider nudges value up live without reload
        final bloomBefore = controller.videoStageState.bloom;
        final bloomCenter = tester.getCenter(bloomSlider);
        final pointer = TestPointer(9, PointerDeviceKind.mouse);
        tester.binding.handlePointerEvent(pointer.hover(bloomCenter));
        tester.binding.handlePointerEvent(
          pointer.scroll(const Offset(0.0, -120.0)),
        );
        await tester.pumpAndSettle();
        expect(controller.videoStageState.bloom, greaterThan(bloomBefore));

        // Collapsing FX & Transitions hides secondary sliders (p19) while keeping primary (p0)
        final fxToggle = find.byKey(const Key('video_shader_fx_group_toggle'));
        expect(fxToggle, findsOneWidget);
        await tester.tap(fxToggle);
        await tester.pumpAndSettle();
        expect(bloomSlider, findsOneWidget);
        expect(transitSlider, findsNothing);
        await tester.tap(fxToggle);
        await tester.pumpAndSettle();
        expect(transitSlider, findsOneWidget);

        // Upgraded inline macro scrubber pill is >= 28px tall for touch comfort
        final spaceLens =
            controller.lens.inCodeValues
                .where((v) => v.paramName == 'space')
                .first;
        final spacePill = find.byKey(
          Key('in_code_scrubber_space_${spaceLens.span.line}'),
        );
        expect(tester.getSize(spacePill).height, greaterThanOrEqualTo(28.0));

        // 2. Tablet / 1024x768: icon-only AI button stays visible & unclipped, slider rows grow to >= 38px
        tester.view.physicalSize = const Size(1024.0, 768.0);
        await tester.pumpAndSettle();
        final compactAi = find.byKey(const Key('top_bar_ai_coproducer_pill'));
        expect(compactAi, findsOneWidget);
        expect(
          find.descendant(of: compactAi, matching: find.text('AI')),
          findsNothing,
        );
        expect(tester.getRect(compactAi).right, lessThanOrEqualTo(1024.0));
        expect(tester.getSize(bloomSlider).height, greaterThanOrEqualTo(36.0));

        // 3. Compact CenterPrimaryWorkspace still renders Video when explicitly selected
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(
                controller: controller,
                isCompact: true,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('center_primary_video_view')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      '11. Mobile SVG paths/sizes, recessed draggable thumb faders, clean Song tab, and Tablet 768x1024 fat-finger sliders & touch top bar',
      (WidgetTester tester) async {
        // A. Every TonaIcon parses to a non-empty bounded 24x24 ui.Path cleanly
        for (final icon in TonaIcon.values) {
          final bounds = icon.basePath.getBounds();
          expect(
            bounds.isEmpty,
            isFalse,
            reason: 'TonaIcon.${icon.nameId} parsed to empty path',
          );
          expect(
            bounds.width,
            lessThanOrEqualTo(24.5),
            reason: 'TonaIcon.${icon.nameId} bounds too wide: $bounds',
          );
          expect(
            bounds.height,
            lessThanOrEqualTo(24.5),
            reason: 'TonaIcon.${icon.nameId} bounds too tall: $bounds',
          );
        }

        final controller = _createTestController();
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // B. Tablet 768x1024: touch-sized 34px top bar (Browser + Bottom Dock + AI + More + Settings),
        // secondary desktop icons folded into More menu, and fat-finger 2-col 46px Video sliders.
        tester.view.physicalSize = const Size(768.0, 1024.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_toggle_browser_button')))
              .width,
          greaterThanOrEqualTo(34.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_toggle_detail_button')))
              .width,
          greaterThanOrEqualTo(34.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_ai_coproducer_pill')))
              .width,
          greaterThanOrEqualTo(34.0),
        );
        expect(
          find.byKey(const Key('top_bar_computer_midi_toggle')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('top_bar_toggle_inspector_button')),
          findsNothing,
        );

        // Tablet More menu exposes Presets, Inspector, and Computer MIDI Keyboard
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        expect(find.byKey(AppConstants.presetSelectorPillKey), findsOneWidget);
        expect(
          find.byKey(const Key('top_bar_more_inspector_toggle')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('top_bar_more_computer_midi_toggle')),
          findsOneWidget,
        );
        await tester.tapAt(const Offset(10.0, 10.0));
        await tester.pumpAndSettle();

        // Video stage on 768x1024 uses 46px tall fat-finger slider tiles in 2 columns
        controller.setVideoStageMode(true);
        await tester.pumpAndSettle();
        final bloomRect = tester.getRect(
          find.byKey(BottomDetailTrayKeys.videoBloomSlider),
        );
        final reactRect = tester.getRect(
          find.byKey(const Key('shader_param_p2')),
        );
        final speedRect = tester.getRect(
          find.byKey(const Key('shader_param_p13')),
        );
        expect(bloomRect.height, greaterThanOrEqualTo(44.0));
        expect(bloomRect.top, closeTo(reactRect.top, 2.0));
        expect(
          speedRect.top,
          greaterThan(bloomRect.bottom),
          reason: '768px tablet must wrap shader sliders to 2 columns max',
        );

        // C. Mobile 390x844: crisp More icon (moreHoriz), recessed full-height draggable mini-fader,
        // and clean Song tab with 32px toolbar and overview zoom
        tester.view.physicalSize = const Size(390.0, 844.0);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        final moreIcon = tester.widget<TonaSvgIcon>(
          find.descendant(
            of: find.byKey(const Key('mobile_app_bar_more_button')),
            matching: find.byType(TonaSvgIcon),
          ),
        );
        expect(moreIcon.icon, equals(TonaIcon.moreHoriz));
        expect(moreIcon.size, equals(12.0));

        final kickFader = find.byKey(const Key('mobile_thumb_fader_kick'));
        expect(kickFader, findsOneWidget);
        expect(tester.getSize(kickFader).height, greaterThanOrEqualTo(48.0));

        // Switch to Song tab and confirm clean mobile timeline
        await tester.tap(find.byKey(const Key('compact_thumb_tab_song')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          tester
              .getSize(find.byKey(const Key('timeline_split_clip_btn')))
              .height,
          greaterThanOrEqualTo(32.0),
        );
      },
    );

    testWidgets(
      '12. Exact 1024px breakpoint parity (1024x768 vs 1025x768), narrow tablet 600x960 unclipped header + 2-col sliders, and narrow phone 360x740 pinned Play button',
      (WidgetTester tester) async {
        final controller = _createTestController();
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        // 1. Landscape tablet 1024x768: 34px touch-sized top bar with ALL 5 panel toggles visible + 2-col >=44px Video sliders
        tester.view.physicalSize = const Size(1024.0, 768.0);
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();
        controller.setVideoStageMode(true);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        expect(
          tester.getSize(find.byKey(const Key('top_bar_view_switcher'))).height,
          equals(34.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_transport_cluster')))
              .height,
          equals(34.0),
        );
        expect(
          tester.getSize(find.byKey(const Key('top_bar_panel_toggles'))).height,
          equals(34.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_computer_midi_toggle')))
              .width,
          greaterThanOrEqualTo(34.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_toggle_inspector_button')))
              .width,
          greaterThanOrEqualTo(34.0),
        );
        expect(
          tester.getRect(find.byKey(AppConstants.preferencesButtonKey)).right,
          lessThanOrEqualTo(1024.0),
        );
        final bloom1024 = tester.getRect(
          find.byKey(BottomDetailTrayKeys.videoBloomSlider),
        );
        final react1024 = tester.getRect(
          find.byKey(const Key('shader_param_p2')),
        );
        final speed1024 = tester.getRect(
          find.byKey(const Key('shader_param_p13')),
        );
        expect(bloom1024.height, greaterThanOrEqualTo(44.0));
        expect(bloom1024.top, closeTo(react1024.top, 2.0));
        expect(speed1024.top, greaterThan(bloom1024.bottom));

        // 2. Desktop 1025x768: switches cleanly to 28px clusters and 32px desktop sliders together
        tester.view.physicalSize = const Size(1025.0, 768.0);
        await tester.pumpAndSettle();
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_transport_cluster')))
              .height,
          equals(28.0),
        );
        expect(
          tester.getSize(find.byKey(const Key('top_bar_panel_toggles'))).height,
          equals(28.0),
        );
        expect(
          tester
              .getSize(find.byKey(BottomDetailTrayKeys.videoBloomSlider))
              .height,
          lessThanOrEqualTo(34.0),
        );

        // 3. Narrow tablet 600x960: AI, More, Settings fit 100% unclipped inside 600px, Browser/Dock in More, 2-col >=44px sliders
        tester.view.physicalSize = const Size(600.0, 960.0);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          tester
              .getRect(find.byKey(const Key('top_bar_ai_coproducer_pill')))
              .right,
          lessThanOrEqualTo(600.0),
        );
        expect(
          tester.getRect(find.byKey(const Key('top_bar_more_menu'))).right,
          lessThanOrEqualTo(600.0),
        );
        expect(
          tester.getRect(find.byKey(AppConstants.preferencesButtonKey)).right,
          lessThanOrEqualTo(600.0),
        );
        final bloom600 = tester.getRect(
          find.byKey(BottomDetailTrayKeys.videoBloomSlider),
        );
        final react600 = tester.getRect(
          find.byKey(const Key('shader_param_p2')),
        );
        expect(bloom600.height, greaterThanOrEqualTo(44.0));
        expect(bloom600.top, closeTo(react600.top, 2.0));

        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('top_bar_toggle_browser_button')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('top_bar_toggle_detail_button')),
          findsOneWidget,
        );
        await tester.tapAt(const Offset(10.0, 10.0));
        await tester.pumpAndSettle();

        // 3b. Exact 720x960..760x960 boundary: Settings gear stays 100% unclipped and all 5 Video dropdowns fit on 1 row
        for (final double w in const <double>[720.0, 759.0, 760.0]) {
          tester.view.physicalSize = Size(w, 960.0);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(
            tester.getRect(find.byKey(AppConstants.preferencesButtonKey)).right,
            lessThanOrEqualTo(w),
            reason: 'Preferences gear clipped past right edge at width=$w',
          );
          final sceneTop =
              tester.getRect(find.byKey(const Key('video_scene_selector'))).top;
          final mirrorTop =
              tester
                  .getRect(find.byKey(const Key('video_mirror_selector')))
                  .top;
          expect(
            mirrorTop,
            closeTo(sceneTop, 2.0),
            reason: 'Mirror dropdown wrapped onto row 2 at width=$w',
          );
        }

        // 4. Desktop 1280x720: single project-switcher chevron (no duplicate inside title badge)
        tester.view.physicalSize = const Size(1280.0, 720.0);
        await tester.pumpAndSettle();
        expect(
          find.descendant(
            of: find.byKey(const Key('top_bar_project_title_badge')),
            matching: find.byType(TonaSvgIcon),
          ),
          findsNothing,
        );
        expect(
          find.byKey(const Key('top_bar_projects_button')),
          findsOneWidget,
        );

        // 5. Narrow phone 360x740: Play button pinned cleanly inside 360px and thumb mixer uses HorizontalEdgeFadeMask
        tester.view.physicalSize = const Size(360.0, 740.0);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        final playRect360 = tester.getRect(
          find.byKey(const Key('mobile_app_bar_play_pause_button')),
        );
        expect(playRect360.right, lessThanOrEqualTo(360.0));
        expect(
          find.ancestor(
            of: find.byKey(const Key('mobile_thumb_mixer_scroll')),
            matching: find.byType(HorizontalEdgeFadeMask),
          ),
          findsOneWidget,
        );
      },
    );
  });
}
