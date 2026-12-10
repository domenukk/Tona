import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/features/visualizers_and_collab/visualizers_collab_and_agent_panel.dart';

void main() {
  testWidgets(
    'CollabSessionDialog polls /api/sync/lan while open and cancels timer on dispose',
    (WidgetTester tester) async {
      var getCount = 0;
      var postCount = 0;
      var serverEnabled = true;
      var serverPeers = 0;
      var serverRttMs = 0.0;

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang.so',
          serverBaseUrl: 'http://127.0.0.1:3000',
          wsBaseUrl: 'ws://127.0.0.1:3000',
        ),
        initialIsPlaying: false,
      );
      expect(controller.bridge.isNativeFfiBound, isFalse);
      addTearDown(controller.dispose);
      controller.setSessionCreateHttpClientFactory(
        () => MockClient((http.Request req) async {
          if (req.url.path == '/api/sync/lan') {
            if (req.method == 'POST') {
              postCount += 1;
              final body = jsonDecode(req.body) as Map<String, dynamic>;
              if (body['enabled'] is bool) {
                serverEnabled = body['enabled'] as bool;
              }
            } else {
              getCount += 1;
            }
            return http.Response(
              jsonEncode(<String, Object?>{
                'enabled': serverEnabled,
                'peer_count': serverPeers,
                'avg_rtt_ms': serverRttMs,
                'bpm': 128.0,
                'is_playing': false,
                'port': 20809,
                'protocol': 'tona-lan-sync-v1',
                'license': 'MIT OR Apache-2.0',
              }),
              200,
              headers: const <String, String>{
                'content-type': 'application/json',
              },
            );
          }
          return http.Response('{}', 200);
        }),
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: CollabSessionDialog(controller: controller)),
        ),
      );
      await tester.pump();
      expect(getCount, equals(1));
      expect(find.text('LAN Sync: On'), findsOneWidget);

      // Simulate a LAN peer arriving while the dialog stays open.
      serverPeers = 1;
      serverRttMs = 1.4;
      await tester.pump(const Duration(seconds: 2));
      await tester.pump();
      expect(getCount, greaterThanOrEqualTo(2));
      expect(find.text('LAN Sync · 1 peer · 1 ms'), findsOneWidget);

      // Simulate a second peer with sub-threshold RTT (< 0.5 ms).
      serverPeers = 2;
      serverRttMs = 0.2;
      await tester.pump(const Duration(seconds: 2));
      await tester.pump();
      expect(find.text('LAN Sync · 2 peers'), findsOneWidget);

      // Tapping the pill posts enabled: false and updates label immediately.
      await tester.tap(find.byKey(const Key('collab_lan_sync_toggle_btn')));
      await tester.pump();
      expect(postCount, equals(1));
      expect(find.text('LAN Sync: Off'), findsOneWidget);

      // Unmounting cancels the periodic timer cleanly (no further polls).
      final countAtClose = getCount;
      await tester.pumpWidget(const MaterialApp(home: SizedBox.shrink()));
      await tester.pump(const Duration(seconds: 6));
      expect(getCount, equals(countAtClose));
    },
  );
}
