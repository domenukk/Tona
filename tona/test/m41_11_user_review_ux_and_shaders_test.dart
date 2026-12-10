import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/web_gpu_shader_canvas.dart';

void main() {
  test(
    'Built-in Video Stage WGSL and GLSL ES 3.00 shaders emit multi-scene procedural cyberpunk/analyzer/tunnel scenes',
    () {
      final compiled = compileAndValidateTonaShader(
        ExtractedTonaShaderSource.presetDefault,
      );
      expect(compiled.isCompiled, isTrue);
      expect(compiled.hasError, isFalse);
      expect(compiled.compiledWgsl, contains('render_cyberpunk_scene'));
      expect(compiled.compiledWgsl, contains('scene_analyzer'));
      expect(compiled.compiledWgsl, contains('scene_kaleido_mandala'));
      expect(compiled.compiledWgsl, contains('scene_neon_tunnel'));
      expect(compiled.compiledGlslEs300, contains('sceneCyberpunk'));
      expect(compiled.compiledGlslEs300, contains('sceneAnalyzer'));
      expect(compiled.compiledGlslEs300, contains('sceneKaleidoMandala'));
      expect(compiled.compiledGlslEs300, contains('sceneNeonTunnel'));
    },
  );

  testWidgets(
    'Desktop studio exposes classical M/S/Arm/Auto track buttons, prominent AI pill when model configured, and Live Session channel strips',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1600.0, 960.0);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final bridge = TonaRustBridge.open();
      final controller = TonaStudioController(bridge: bridge);
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Desktop Arrangement track headers always expose Mute, Solo, Record Arm, and Automation
      expect(find.byKey(const Key('track_mute_btn_warm_bass')), findsOneWidget);
      expect(find.byKey(const Key('track_solo_btn_warm_bass')), findsOneWidget);
      expect(find.byKey(const Key('track_arm_btn_warm_bass')), findsOneWidget);
      expect(find.byKey(const Key('track_auto_btn_warm_bass')), findsOneWidget);

      // 2. Top-bar AI Co-Producer button is always discoverable on desktop and surfaces model name once configured
      final aiPill = find.byKey(const Key('top_bar_ai_coproducer_pill'));
      expect(aiPill, findsOneWidget);
      expect(
        find.descendant(of: aiPill, matching: find.text('AI')),
        findsOneWidget,
      );
      await controller.preferencesVm.configureAiAgent(
        endpointUrl: 'http://127.0.0.1:8080/v1',
        modelName: 'ferrislm-qwen3.5',
      );
      await tester.pumpAndSettle();
      expect(aiPill, findsOneWidget);
      expect(
        find.descendant(of: aiPill, matching: find.textContaining('ferrislm')),
        findsOneWidget,
      );

      // 3. Switching to Live view renders per-track Session Channel Mix strips
      await tester.tap(find.byKey(const Key('view_switcher_live')));
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('live_session_strip_warm_bass')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('live_strip_fader_warm_bass')),
        findsOneWidget,
      );
      expect(find.byKey(const Key('top_bar_more_menu')), findsOneWidget);
      expect(find.byKey(AppConstants.topBarMasterMeterKey), findsOneWidget);
    },
  );

  testWidgets(
    'Arrangement keeps crisp 56px default tracks on 1080p and supports Ableton Alt+Scroll, H/Alt+U, Alt+Drag resize, and minimap/ruler vertical drag zoom',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1920.0, 1080.0);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final bridge = TonaRustBridge.open();
      final controller = TonaStudioController(bridge: bridge);
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Default track row height on 1920x1080 must stay crisp 56px (never stretched to 103px).
      final bassLane = find.byKey(const Key('timeline_track_lane_warm_bass'));
      expect(bassLane, findsOneWidget);
      expect(
        tester.getSize(bassLane).height,
        closeTo(AppConstants.arrangementTrackRowHeight, 1.0),
      );

      // 2. Alt + Scroll vertically zooms track heights up and down smoothly across 44..240px.
      final timelineCenter = tester.getCenter(
        find.byKey(const Key('center_stage_multitrack_timeline')),
      );
      await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
      final pointer = TestPointer(1, PointerDeviceKind.mouse);
      tester.binding.handlePointerEvent(pointer.hover(timelineCenter));
      tester.binding.handlePointerEvent(
        pointer.scroll(const Offset(0.0, -120.0)),
      );
      await tester.pumpAndSettle();
      expect(controller.trackVerticalZoom, greaterThan(1.1));
      expect(tester.getSize(bassLane).height, greaterThan(60.0));
      await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);

      // 3. Optimize Track Heights button (H) toggles fit-to-viewport vs default 56px; Alt+U folds to 44px.
      final fitVBtn = find.byKey(const Key('timeline_vzoom_fit_btn'));
      expect(fitVBtn, findsOneWidget);
      await tester.tap(fitVBtn);
      await tester.pumpAndSettle();
      final optimizedH = tester.getSize(bassLane).height;
      expect(
        optimizedH,
        isNot(closeTo(AppConstants.arrangementTrackRowHeight, 1.0)),
      );

      await tester.tap(fitVBtn);
      await tester.pumpAndSettle();
      expect(
        tester.getSize(bassLane).height,
        closeTo(AppConstants.arrangementTrackRowHeight, 1.0),
      );

      controller.toggleFoldAllTracks();
      await tester.pumpAndSettle();
      expect(
        tester.getSize(bassLane).height,
        closeTo(
          TonaStudioControllerTrackErgonomicsExt.minTrackRowHeightPx,
          1.0,
        ),
      );
      controller.toggleFoldAllTracks();
      await tester.pumpAndSettle();

      // 4. Alt + Drag on a track bottom height splitter resizes all tracks uniformly.
      final splitter = find.byKey(const Key('track_height_splitter_warm_bass'));
      expect(splitter, findsOneWidget);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
      await tester.drag(splitter, const Offset(0.0, 50.0));
      await tester.pumpAndSettle();
      await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
      final resizedBass = controller.customTrackHeightFor('warm_bass');
      final resizedLead = controller.customTrackHeightFor('lead');
      expect(resizedBass, isNotNull);
      expect(resizedBass!, closeTo(86.0, 4.0));
      expect(resizedLead, equals(resizedBass));
      controller.resetAllCustomTrackHeights();
      await tester.pumpAndSettle();

      // 5. Ableton magnifying-glass vertical drag-to-zoom on Overview Minimap and Time Ruler.
      final initialPpb = controller.arranger.pxPerBeat;
      final minimap = find.byKey(const Key('arrangement_minimap_canvas'));
      expect(minimap, findsOneWidget);
      await tester.drag(minimap, const Offset(0.0, 40.0));
      await tester.pumpAndSettle();
      final zoomedInPpb = controller.arranger.pxPerBeat;
      expect(zoomedInPpb, greaterThan(initialPpb * 1.2));

      final ruler = find.byKey(const Key('timeline_bar_ruler_meter_menu_zone'));
      expect(ruler, findsOneWidget);
      await tester.drag(ruler, const Offset(0.0, -40.0));
      await tester.pumpAndSettle();
      expect(controller.arranger.pxPerBeat, lessThan(zoomedInPpb * 0.9));
    },
  );
}
