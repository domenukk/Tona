import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';

const List<String> _kBannedUiTrademarks = <String>[
  'op-1',
  'op-xy',
  'ko-ii',
  'ableton',
  'skynet',
  'moog',
  'roland',
  'rhodes',
  'wurlitzer',
  'bitwig',
  'logic pro',
  'fl studio',
  'pro tools',
];

const List<String> _kBannedInternalJargon = <String>[
  'low_freq',
  'high_freq',
  'low_gain',
  'high_gain',
  'peak1_freq',
  'peak1_gain',
  'jj working copy',
  '.vibe / jj',
  'tier 1: live host',
  'tier 2:',
  'tier 3:',
  'ycocg',
  '.vstem',
  '⚙',
];

const String _kM407Script = '''
bpm: 126
root: C3
scale: #minor

kick = Drum()
sub = Sub(cutoff: 420hz, res: 0.25)
  .eq(low_freq: 110hz, low_gain: 2.0db, peak1_freq: 950hz, peak1_gain: -1.5db, high_freq: 7200hz, high_gain: 1.2db)
  .compress(thresh: -18db, ratio: 4.0)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.30)
  .reverb(room_size: 0.55, pre_delay: 18ms, mix: 0.28)
chop = Sample("cyber_synth_chop.wav", slices: 8)
rack = DrumRack(sample: "analog_kick")
pad = PolySynth(waveform: #triangle, cutoff: 1200hz)
hat = Drum()
snare = Drum()

kick -> sub.compress.sidechain

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat   [_ x _ x  _ x _ x  _ x _ x  _ x _ x]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    sub   [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead  [C4 Eb4 G4 Bb4  C5 _ G4 _  F4 Ab4 C5 _  G4 _ Eb4 _]
    pad   [[C3 Eb3 G3] _ _ _  [F3 Ab3 C4] _ _ _]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    sub   [C2 C2 _ Eb2  F2 _ G2 _  C2 C2 _ Bb1  Ab1 _ G1 _]
    lead  [C5 _ Bb4 G4  F4 G4 Eb4 _  C5 _ D5 Eb5  Bb4 _ G4 _]
    pad   [[C3 G3 C4] _ _ _  [Ab2 Eb3 Ab3] _ _ _]
}

song {
    #intro
    #drop
}
''';

double contrastRatio(Color a, Color b) {
  final l1 = a.computeLuminance();
  final l2 = b.computeLuminance();
  return (math.max(l1, l2) + 0.05) / (math.min(l1, l2) + 0.05);
}

void expectCleanText(String text, {required String contextLabel}) {
  final lower = text.toLowerCase();
  for (final brand in _kBannedUiTrademarks) {
    expect(
      lower.contains(brand),
      isFalse,
      reason: '$contextLabel contains trademark "$brand": "$text"',
    );
  }
  for (final jargon in _kBannedInternalJargon) {
    expect(
      lower.contains(jargon),
      isFalse,
      reason: '$contextLabel contains internal jargon "$jargon": "$text"',
    );
  }
}

void assertAllVisibleTextsClean(WidgetTester tester, String surfaceLabel) {
  for (final element in find.byType(Text).evaluate()) {
    final textWidget = element.widget as Text;
    final raw = textWidget.data ?? textWidget.textSpan?.toPlainText() ?? '';
    if (raw.trim().isEmpty) continue;
    // Skip raw Tona code lines rendered inside TonaCodeEditorPanel.
    bool insideCodeEditor = false;
    element.visitAncestorElements((Element ancestor) {
      if (ancestor.widget is TonaCodeEditorPanel) {
        insideCodeEditor = true;
        return false;
      }
      return true;
    });
    if (insideCodeEditor) continue;
    expectCleanText(raw, contextLabel: '$surfaceLabel Text');
  }
}

Future<void> settleUi(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 360));
  await tester.pump(const Duration(milliseconds: 60));
}

Future<void> configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> createController(
  String tag, {
  String script = _kM407Script,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m40_7_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
    initialScript: script,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

BoxDecoration? boxDecorationOf(WidgetTester tester, Key key) {
  final finder = find.byKey(key);
  expect(finder, findsOneWidget, reason: 'Expected Container with key $key');
  final container = tester.widget<Container>(finder);
  return container.decoration as BoxDecoration?;
}

bool isBorderless(BoxDecoration? deco) {
  if (deco == null || deco.border == null) return true;
  final border = deco.border;
  if (border is Border) {
    return border.top.color.a == 0.0 &&
        border.bottom.color.a == 0.0 &&
        border.left.color.a == 0.0 &&
        border.right.color.a == 0.0;
  }
  return false;
}
