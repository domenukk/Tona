import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M6.3 Dynamic AI Proxy Endpoint Model Discovery Models & Endpoints', () {
    test(
      'parseModelsEndpointJson parses OpenAI-compatible AI Proxy data list format',
      () {
        const jsonBody = '''
      {
        "object": "list",
        "data": [
          {"id": "tona-synth-pro-v1", "object": "model", "owned_by": "studio-proxy"},
          {"id": "tona-melody-expert", "object": "model", "owned_by": "studio-proxy"}
        ]
      }
      ''';

        final models = StudioPreferences.parseModelsEndpointJson(jsonBody);
        expect(
          models,
          equals(<String>['tona-synth-pro-v1', 'tona-melody-expert']),
        );
      },
    );

    test(
      'parseModelsEndpointJson parses provider models dictionary format',
      () {
        const jsonBody = '''
      {
        "models": [
          {"name": "models/custom-audio-llm-1", "displayName": "Audio LLM 1"},
          {"name": "models/generative-drums-v2", "displayName": "Drum Generator"}
        ]
      }
      ''';

        final models = StudioPreferences.parseModelsEndpointJson(jsonBody);
        expect(
          models,
          equals(<String>['custom-audio-llm-1', 'generative-drums-v2']),
        );
      },
    );

    test('parseModelsEndpointJson parses raw string list in models field', () {
      const jsonBody = '''
      {
        "models": ["model-a", "model-b", "model-c"]
      }
      ''';

      final models = StudioPreferences.parseModelsEndpointJson(jsonBody);
      expect(models, equals(<String>['model-a', 'model-b', 'model-c']));
    });

    test(
      'parseModelsEndpointJson throws FormatException on empty model array',
      () {
        const jsonBody = '{"data": []}';
        expect(
          () => StudioPreferences.parseModelsEndpointJson(jsonBody),
          throwsA(
            isA<FormatException>().having(
              (e) => e.message,
              'message',
              contains('No models discovered'),
            ),
          ),
        );
      },
    );

    test(
      'parseModelsEndpointJson throws FormatException on invalid/malformed JSON',
      () {
        expect(
          () => StudioPreferences.parseModelsEndpointJson('this is not json'),
          throwsA(isA<FormatException>()),
        );
        expect(
          () => StudioPreferences.parseModelsEndpointJson('[1, 2, 3]'),
          throwsA(isA<FormatException>()),
        );
      },
    );

    test(
      'resolveAiProxyUrl resolves precedence: env override > configured > hostOrigin > fallback',
      () {
        // 1. Explicit env URL takes precedence
        final envUrl = StudioPreferences.resolveAiProxyUrl(
          environmentUrl: 'http://custom-proxy.example.com:9000',
          configuredUrl: 'http://localhost:8080',
          hostOrigin: 'http://192.168.1.50:3000',
        );
        expect(envUrl, equals('http://custom-proxy.example.com:9000'));

        // 2. Configured URL when non-empty and non-auto
        final configUrl = StudioPreferences.resolveAiProxyUrl(
          configuredUrl: 'http://studio-agent.local:11434',
          hostOrigin: 'http://192.168.1.50:3000',
        );
        expect(configUrl, equals('http://studio-agent.local:11434'));

        // 3. Host origin when configured is 'auto'
        final webOriginUrl = StudioPreferences.resolveAiProxyUrl(
          configuredUrl: 'auto',
          hostOrigin: 'https://tona.cloud',
        );
        expect(webOriginUrl, equals('https://tona.cloud'));

        // 4. Unconfigured desktop fallback returns empty string (never probes hardcoded loopback port)
        final fallbackUrl = StudioPreferences.resolveAiProxyUrl(
          configuredUrl: 'auto',
          hostOrigin: '',
        );
        expect(fallbackUrl, isEmpty);
      },
    );

    test(
      'resolveDefaultAiProxyUrl uses TONA_AI_PROXY_URL / OPENAI_BASE_URL / GEMINI_API_BASE_URL env overrides',
      () {
        final resolvedTona = resolveDefaultAiProxyUrl(
          environmentOverride: <String, String>{
            'TONA_AI_PROXY_URL': 'http://10.0.0.5:11434',
            'OPENAI_BASE_URL': 'http://10.0.0.6:11434',
          },
        );
        expect(resolvedTona, equals('http://10.0.0.5:11434'));

        final resolvedOpenAi = resolveDefaultAiProxyUrl(
          environmentOverride: <String, String>{
            'OPENAI_BASE_URL': 'http://10.0.0.6:11434',
          },
        );
        expect(resolvedOpenAi, equals('http://10.0.0.6:11434'));

        final resolvedGemini = resolveDefaultAiProxyUrl(
          environmentOverride: <String, String>{
            'GEMINI_API_BASE_URL': 'http://10.0.0.7:11434',
          },
        );
        expect(resolvedGemini, equals('http://10.0.0.7:11434'));
      },
    );

    test('resolveDefaultAiProxyUrl uses web origin override on web', () {
      final resolved = resolveDefaultAiProxyUrl(
        webUriOverride: Uri.parse('http://production-daw.app:8080/studio'),
      );
      expect(resolved, equals('http://production-daw.app:8080'));
    });

    test('fetchModelsFromEndpoint succeeds with httpGetOverride', () async {
      final models = await StudioPreferences.fetchModelsFromEndpoint(
        'http://localhost:11434',
        httpGetOverride: (String url) async {
          expect(url, equals('http://localhost:11434/v1/models'));
          return jsonEncode(<String, dynamic>{
            'data': <Map<String, dynamic>>[
              <String, dynamic>{'id': 'agent-chord-gen'},
              <String, dynamic>{'id': 'agent-beat-slicer'},
            ],
          });
        },
      );

      expect(models, equals(<String>['agent-chord-gen', 'agent-beat-slicer']));
    });

    test(
      'resolveModelsEndpointUrl avoids duplicating /v1 for flm serve endpoints',
      () async {
        expect(
          StudioPreferences.resolveModelsEndpointUrl('http://127.0.0.1:8080'),
          equals('http://127.0.0.1:8080/v1/models'),
        );
        expect(
          StudioPreferences.resolveModelsEndpointUrl(
            'http://127.0.0.1:8080/v1/',
          ),
          equals('http://127.0.0.1:8080/v1/models'),
        );
        expect(
          StudioPreferences.resolveModelsEndpointUrl(
            'http://127.0.0.1:8080/v1/chat/completions',
          ),
          equals('http://127.0.0.1:8080/v1/models'),
        );
        expect(
          StudioPreferences.resolveModelsEndpointUrl(
            'http://127.0.0.1:8080/v1/models',
          ),
          equals('http://127.0.0.1:8080/v1/models'),
        );
        String? queriedUrl;
        final models = await StudioPreferences.fetchModelsFromEndpoint(
          'http://127.0.0.1:8080/v1',
          httpGetOverride: (String url) async {
            queriedUrl = url;
            return jsonEncode(<String, dynamic>{
              'data': <Map<String, dynamic>>[
                <String, dynamic>{'id': 'local-flm-model'},
              ],
            });
          },
        );
        expect(queriedUrl, equals('http://127.0.0.1:8080/v1/models'));
        expect(models, equals(<String>['local-flm-model']));
      },
    );

    test(
      'fetchModelsFromEndpoint fails loudly with HttpException on server error',
      () async {
        expect(
          () => StudioPreferences.fetchModelsFromEndpoint(
            'http://localhost:11434',
            httpGetOverride: (String url) async {
              throw const HttpException('502 Bad Gateway');
            },
          ),
          throwsA(
            isA<HttpException>().having(
              (e) => e.message,
              'message',
              contains('Failed to query models'),
            ),
          ),
        );
      },
    );

    test(
      'fetchModelsFromEndpoint fails loudly with SocketException on unreachable endpoint without mocks',
      () async {
        // Connects to an unused local port without mock/dummy fallback: must throw
        expect(
          () => StudioPreferences.fetchModelsFromEndpoint(
            'http://127.0.0.1:59999',
          ),
          throwsA(isA<Exception>()),
        );
      },
    );

    test('Zero hardcoded vendor model names in default preferences', () {
      const defaultPrefs = StudioPreferences.defaults;
      expect(defaultPrefs.agent.modelName, equals('auto'));
      expect(defaultPrefs.agent.modelName, isNot(contains('-pro')));
      expect(defaultPrefs.agent.modelName, isNot(contains('-sonnet')));
    });
  });

  group('M6.3 PreferencesModal Agent Tab Dynamic Discovery Widget Tests', () {
    testWidgets(
      'Tapping Discover /v1/models queries endpoint and populates model dropdown',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() => tester.view.resetPhysicalSize());

        var queriedUrl = '';
        const testEndpoint = 'http://ai-proxy.example.com:11434';

        final initialPrefs = StudioPreferences.defaults.copyWith(
          agent: StudioPreferences.defaults.agent.copyWith(
            endpointUrl: testEndpoint,
            modelName: 'initial-dummy-model',
          ),
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: initialPrefs,
                onSavePreferences: (_) {},
                availableModels: const <String>['initial-dummy-model'],
                httpGetOverride: (String url) async {
                  queriedUrl = url;
                  return jsonEncode(<String, dynamic>{
                    'data': <Map<String, dynamic>>[
                      <String, dynamic>{'id': 'discovered-groove-model'},
                      <String, dynamic>{'id': 'discovered-mixing-agent'},
                    ],
                  });
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Navigate to Agent tab
        final agentTabFinder = find.text('AI Co-Producer');
        expect(agentTabFinder, findsOneWidget);
        await tester.tap(agentTabFinder);
        await tester.pumpAndSettle();

        // Verify initial UI elements exist
        final discoverBtn = find.byKey(
          const Key('pref_agent_discover_models_btn'),
        );
        expect(discoverBtn, findsOneWidget);

        // Tap Discover /v1/models button
        await tester.tap(discoverBtn);
        await tester.pumpAndSettle();

        // Check queried URL
        expect(queriedUrl, equals('$testEndpoint/v1/models'));

        // Verify status text updated
        expect(find.textContaining('2 models connected'), findsOneWidget);

        // Dropdown should now contain discovered models
        final modelDropdown = find.byKey(
          const Key('pref_agent_model_dropdown'),
        );
        expect(modelDropdown, findsOneWidget);
        await tester.tap(modelDropdown);
        await tester.pumpAndSettle();

        expect(
          find.text('discovered-groove-model').hitTestable(),
          findsWidgets,
        );
        expect(
          find.text('discovered-mixing-agent').hitTestable(),
          findsWidgets,
        );
      },
    );

    testWidgets('Surfaces error banner when /v1/models is unreachable', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() => tester.view.resetPhysicalSize());

      final initialPrefs = StudioPreferences.defaults.copyWith(
        agent: StudioPreferences.defaults.agent.copyWith(
          endpointUrl: 'http://broken-agent.local:9999',
        ),
      );

      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(
            body: PreferencesModal(
              initialPreferences: initialPrefs,
              onSavePreferences: (_) {},
              httpGetOverride: (String url) async {
                throw const SocketException(
                  'Connection refused by target machine',
                );
              },
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Switch to Agent tab
      await tester.tap(find.text('AI Co-Producer'));
      await tester.pumpAndSettle();

      // Tap Discover button
      await tester.tap(find.byKey(const Key('pref_agent_discover_models_btn')));
      await tester.pumpAndSettle();

      // Error banner must be visible with diagnostic message
      final errorBanner = find.byKey(
        const Key('pref_agent_discovery_error_banner'),
      );
      expect(errorBanner, findsOneWidget);
      expect(
        find.descendant(
          of: errorBanner,
          matching: find.textContaining('Connection refused'),
        ),
        findsOneWidget,
      );
    });
  });
}
