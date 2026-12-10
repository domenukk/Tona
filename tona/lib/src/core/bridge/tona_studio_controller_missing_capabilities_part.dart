part of 'tona_studio_controller.dart';

extension TonaStudioControllerMissingCapabilitiesExt on TonaStudioController {
  MissingCapabilityPolicy get missingCapabilityPolicy =>
      _missingCapabilityPolicy;

  bool get isDownloadingVocalModel => _isDownloadingVocalModel;

  /// Missing-capability diagnostics (`ModelNotInstalled` or `HostCapabilityUnavailable`) on the
  /// active document lens.
  List<TonaDiagnostic> get missingCapabilityDiagnostics => <TonaDiagnostic>[
    for (final d in _lens.diagnostics)
      if (d.codeKind.isMissingCapability &&
          !d.message.contains(
            MissingCapabilityDiagnosticMarkers.inactiveExternalIoSuffix,
          ))
        d,
  ];

  /// Missing-capability errors currently blocking compilation under `MissingCapabilityPolicy.error`.
  List<TonaDiagnostic> get blockingMissingCapabilityErrors => <TonaDiagnostic>[
    for (final d in missingCapabilityDiagnostics)
      if (d.isError) d,
  ];

  /// Non-blocking `W011` warnings for tracks currently playing from verified fresh frozen stems.
  List<TonaDiagnostic> get frozenStemPlaybackDiagnostics => <TonaDiagnostic>[
    for (final d in missingCapabilityDiagnostics)
      if (!d.isError &&
          d.message.contains(
            MissingCapabilityDiagnosticMarkers.playingFrozenStemPrefix,
          ))
        d,
  ];

  /// Non-blocking `W011` warnings for frozen stems skipped because they are stale, missing, or damaged.
  List<TonaDiagnostic> get staleOrDamagedFrozenStemDiagnostics =>
      <TonaDiagnostic>[
        for (final d in missingCapabilityDiagnostics)
          if (!d.isError &&
              MissingCapabilityDiagnosticMarkers.isStaleOrDamagedStemMessage(
                d.message,
              ))
            d,
      ];

  /// Whether the banner is purely informational (fresh frozen stem(s) playing cleanly under strict mode).
  bool get isQuietFrozenStemInfoBanner =>
      !_isDownloadingVocalModel &&
      blockingMissingCapabilityErrors.isEmpty &&
      _missingCapabilityPolicy == MissingCapabilityPolicy.error &&
      frozenStemPlaybackDiagnostics.isNotEmpty &&
      staleOrDamagedFrozenStemDiagnostics.isEmpty;

  /// Distinct downloadable vocal model kinds needed to resolve current diagnostics.
  List<VocalModelKindId> get missingDownloadableVocalModels {
    final seen = <VocalModelKindId>{};
    final ordered = <VocalModelKindId>[];
    for (final d in missingCapabilityDiagnostics) {
      final isVocalDiag =
          d.codeKind == DiagnosticCodeKind.modelNotInstalled ||
          d.message.contains(
            MissingCapabilityDiagnosticMarkers.neuralVoiceConstructorPrefix,
          );
      if (!isVocalDiag) continue;
      final kind = VocalModelKindId.inferFromDiagnosticMessage(d.message);
      if (seen.add(kind)) {
        ordered.add(kind);
      }
    }
    return ordered;
  }

  String _currentMissingSignature() {
    final relevant = missingCapabilityDiagnostics;
    if (relevant.isEmpty) return '';
    return '${_missingCapabilityPolicy.wireValue}:'
        '${relevant.map((d) => '${d.severity}:${d.message}').join('|')}';
  }

  /// Whether the top-level Missing Capability prompt strip should be displayed.
  bool get shouldShowMissingCapabilityBanner {
    if (_isDownloadingVocalModel) return true;
    final sig = _currentMissingSignature();
    if (sig.isEmpty || sig == _dismissedMissingCapabilitySignature) {
      return false;
    }
    if (blockingMissingCapabilityErrors.isNotEmpty ||
        frozenStemPlaybackDiagnostics.isNotEmpty ||
        staleOrDamagedFrozenStemDiagnostics.isNotEmpty) {
      return true;
    }
    return _missingCapabilityPolicy != MissingCapabilityPolicy.error &&
        missingCapabilityDiagnostics.isNotEmpty;
  }

  void dismissMissingCapabilityBanner() {
    final sig = _currentMissingSignature();
    if (sig.isEmpty) return;
    _dismissedMissingCapabilitySignature = sig;
    notifyStudioChanged();
  }

  /// Concise, jargon-free human summary for the Missing Capability prompt bar.
  String get missingCapabilitySummaryText {
    if (_isDownloadingVocalModel) {
      return _vocalModelDownloadStatus ?? 'Downloading vocal model...';
    }
    final blocking = blockingMissingCapabilityErrors;
    final models = missingDownloadableVocalModels;
    final frozenCount = frozenStemPlaybackDiagnostics.length;
    final hasStaleStem = staleOrDamagedFrozenStemDiagnostics.isNotEmpty;
    if (blocking.isNotEmpty) {
      final base =
          models.isNotEmpty
              ? 'Missing vocal model: ${models.map((m) => '${m.displayName} (${m.approxMegabytes} MB)').join(', ')}'
              : 'Missing external plugin on this device';
      return hasStaleStem ? '$base · frozen stem out of date' : base;
    }
    return switch (_missingCapabilityPolicy) {
      MissingCapabilityPolicy.ignore =>
        hasStaleStem
            ? 'Missing plugins or vocal models are muted · frozen stem out of date'
            : 'Missing plugins or vocal models are muted',
      MissingCapabilityPolicy.replace =>
        hasStaleStem
            ? 'Missing plugins or vocal models use built-in stand-ins · frozen stem out of date'
            : 'Missing plugins or vocal models use built-in stand-ins',
      MissingCapabilityPolicy.error =>
        frozenCount == 1
            ? 'Playing frozen stem for 1 unavailable track'
            : frozenCount > 1
            ? 'Playing frozen stems for $frozenCount unavailable tracks'
            : hasStaleStem
            ? 'Frozen stem out of date — using fallback'
            : '',
    };
  }

  /// Updates the active [`MissingCapabilityPolicy`] in Rust (Native FFI & Web Worker) and reloads
  /// both the document lens and the live audio graph.
  Future<void> setMissingCapabilityPolicy(
    MissingCapabilityPolicy policy,
  ) async {
    if (_isDisposed) return;
    _missingCapabilityPolicy = policy;
    _dismissedMissingCapabilitySignature = null;
    final req = <String, dynamic>{
      'cmd': 'set_missing_policy',
      'policy': policy.wireValue,
    };
    try {
      if (webBridge != null && !bridge.isNativeFfiBound) {
        final resp = await webBridge!.executeCommand(req);
        if (_isDisposed) return;
        _applyBridgeResponse(
          TonaStudioController._normalizeBridgeResponse(resp),
        );
        _webAudio.loadScript(_sourceCode);
      } else if (bridge.isNativeFfiBound) {
        final resp = bridge.executeNativeCommandSync(req);
        if (_isDisposed) return;
        _applyLoadScriptBridgeResponse(resp);
      } else {
        final resp = await bridge.executeCommand(req);
        if (_isDisposed) return;
        _applyBridgeResponse(resp);
      }
    } on Object catch (err) {
      debugPrint(
        '[TonaStudioController] setMissingCapabilityPolicy(${policy.wireValue}) failed: $err',
      );
    }
    if (_isDisposed) return;
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Downloads all missing neural vocal models required by the current composition (OPFS on Web,
  /// `flm-get` cache on Native) and reloads the composition so neural vocals render live.
  Future<bool> downloadMissingVocalModels() async {
    if (_isDisposed || _isDownloadingVocalModel) return false;
    final models = missingDownloadableVocalModels;
    if (models.isEmpty) return false;

    _isDownloadingVocalModel = true;
    _dismissedMissingCapabilitySignature = null;
    var allSucceeded = true;

    try {
      for (final kind in models) {
        if (_isDisposed) return false;
        _vocalModelDownloadStatus =
            'Downloading ${kind.displayName} (${kind.approxMegabytes} MB)...';
        notifyStudioChanged();

        final req = <String, dynamic>{
          'cmd': 'pull_vocal_model',
          'kind': kind.wireValue,
        };
        final Map<String, dynamic> resp;
        if (webBridge != null && !bridge.isNativeFfiBound) {
          final raw = await webBridge!.executeCommand(req);
          resp = TonaStudioController._normalizeBridgeResponse(raw);
        } else if (bridge.isNativeFfiBound) {
          resp = await bridge.executeCommand(req);
        } else {
          allSucceeded = false;
          setStatusBanner(
            'Cannot download ${kind.displayName}: runtime unavailable',
          );
          break;
        }

        if (_isDisposed) return false;
        if (resp['status'] == 'error') {
          allSucceeded = false;
          final errMsg = (resp['message'] as String?) ?? 'Download failed';
          setStatusBanner('${kind.displayName} download failed: $errMsg');
          break;
        }
        _applyBridgeResponse(resp);
      }

      if (allSucceeded && !_isDisposed) {
        if (webBridge != null && !bridge.isNativeFfiBound) {
          final reloadResp = await webBridge!.executeCommand(<String, dynamic>{
            'cmd': 'load_script',
            'code': _sourceCode,
            'quantized': true,
            'revision': _revision,
          });
          if (!_isDisposed) {
            _applyLoadScriptBridgeResponse(
              TonaStudioController._normalizeBridgeResponse(reloadResp),
            );
            _webAudio.loadScript(_sourceCode);
          }
        } else if (bridge.isNativeFfiBound) {
          loadScript(_sourceCode, quantized: true);
        }
        setStatusBanner('Vocal model ready — playing live');
      }
    } on Object catch (err) {
      allSucceeded = false;
      if (!_isDisposed) {
        setStatusBanner('Vocal model download failed: $err');
      }
    } finally {
      _isDownloadingVocalModel = false;
      _vocalModelDownloadStatus = null;
      if (!_isDisposed) {
        syncStoreSlicesFromCurrentState();
        notifyStudioChanged();
      }
    }
    return allSucceeded;
  }
}
