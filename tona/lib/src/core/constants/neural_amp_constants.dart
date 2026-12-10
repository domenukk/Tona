/// Single source of truth for `NeuralAmp` (`.nam`) module aliases, method names,
/// and model-path parameter keys (matching `crates/tonband/src/modules/registry/extended.rs`).
abstract final class NeuralAmpConstants {
  static const String canonicalModuleName = 'NeuralAmp';
  static const String canonicalMethodName = 'nam';
  static const String modelDirPrefix = 'models/';
  static const String fileExtension = '.nam';
  static const String filePickerAcceptFilter = '.nam,application/json';
  static const String loadNamPillLabel = 'Load .nam';

  /// Lowercase underscore-stripped device type aliases for UI routing checks.
  static const Set<String> normalizedDeviceAliases = <String>{
    'neuralamp',
    'nam',
    'ampsim',
    'ampmodeler',
    'guitaramp',
  };

  /// Snake-case chained method aliases in `.tona` source code.
  static const List<String> methodAliases = <String>[
    'nam',
    'neural_amp',
    'amp_sim',
    'amp_modeler',
    'guitar_amp',
  ];

  /// Ordered parameter keys accepted for a `.nam` capture path (longest first).
  static const List<String> modelParamKeys = <String>[
    'model_path',
    'model',
    'path',
  ];

  static bool isNeuralAmpDeviceType(String deviceType) =>
      normalizedDeviceAliases.contains(
        deviceType.trim().toLowerCase().replaceAll('_', ''),
      );

  static bool isNamModelParamName(String paramName) =>
      modelParamKeys.contains(paramName.trim().toLowerCase());

  static bool isNamModelParam({
    required String deviceType,
    required String paramName,
  }) => isNeuralAmpDeviceType(deviceType) && isNamModelParamName(paramName);
}
