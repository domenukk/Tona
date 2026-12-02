import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/features/browser/browser_models.dart';

void main() {
  group('resolveStaticAssetUri', () {
    final rootBase = Uri.parse('https://studio.example/');
    final projectPageBase = Uri.parse('https://user.example/project/?x=1#/');

    test('keeps root deployments on the same URLs as before', () {
      expect(
        resolveStaticAssetUri(
          '/samples/amen.wav',
          baseUri: rootBase,
        ).toString(),
        'https://studio.example/samples/amen.wav',
      );
    });

    test('resolves root-style sample paths under a project sub-path', () {
      expect(
        resolveStaticAssetUri(
          '/samples/amen.wav',
          baseUri: projectPageBase,
        ).toString(),
        'https://user.example/project/samples/amen.wav',
      );
    });

    test('leaves API routes origin-absolute and full URLs untouched', () {
      expect(
        resolveStaticAssetUri(
          '/api/tona/blobs/abc',
          baseUri: projectPageBase,
        ).path,
        '/api/tona/blobs/abc',
      );
      expect(
        resolveStaticAssetUri(
          'https://cdn.example/a.wav',
          baseUri: projectPageBase,
        ).toString(),
        'https://cdn.example/a.wav',
      );
    });
  });
}
