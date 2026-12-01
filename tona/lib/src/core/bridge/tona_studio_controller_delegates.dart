part of 'tona_studio_controller.dart';

extension TonaStudioControllerDelegates on TonaStudioController {
  static int _presenceSeqMs = 0;

  int _nextUnthrottledPresenceMs() {
    final now = DateTime.now().millisecondsSinceEpoch;
    _presenceSeqMs = math.max(now, _presenceSeqMs + 40);
    return _presenceSeqMs;
  }

  static int _lineStartByteOffset(String src, int targetLine) {
    if (targetLine <= 1 || src.isEmpty) return 0;
    int currentLine = 1;
    for (int i = 0; i < src.length; i++) {
      if (src.codeUnitAt(i) == 0x0A && ++currentLine == targetLine) {
        return (i + 1).clamp(0, src.length);
      }
    }
    return src.length;
  }

  void focusScriptAtLineAndBroadcast(
    int? line, {
    int? byteOffset,
    String? trackId,
    String? clipId,
  }) {
    final activeSrc = activeFileSourceCode;
    final resolvedLine = (line ?? 1).clamp(1, 100000);
    _activeLineNumber = resolvedLine;
    _cursorByteOffset = (byteOffset ??
            _lineStartByteOffset(activeSrc, resolvedLine))
        .clamp(0, activeSrc.length);
    _explicitFocusScriptSeq++;
    broadcastLocalPresenceFrame(
      cursorLine: _activeLineNumber,
      cursorCol: 1,
      selectedTrackId: trackId ?? _selectedInstrumentId,
      selectedClipId: clipId ?? activeClipId,
      nowMs: _nextUnthrottledPresenceMs(),
    );
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      collab.sendWsMessage(<String, dynamic>{
        'type': 'update_cursor',
        'peer_id': localPeerId,
        'cursor_byte': _cursorByteOffset,
        'active_section': _telemetry.activeSection,
        'active_instrument': trackId ?? _selectedInstrumentId,
      });
    }
    notifyStudioChanged();
  }

  String? _resolveSectionNameForClip({
    double? beat,
    String? clipId,
    String? label,
  }) {
    if (beat != null) {
      for (final s in _lens.sections) {
        if (beat >= s.startBeat - 0.1 &&
            beat < s.startBeat + s.durationBeats - 0.1) {
          return s.name.replaceFirst('#', '');
        }
      }
    }
    final hay = '${clipId ?? ''} ${label ?? ''}'.toLowerCase();
    for (final s in _lens.sections) {
      final clean = s.name.replaceFirst('#', '').toLowerCase();
      if (clean.isNotEmpty &&
          (hay.contains('_$clean') ||
              hay.contains('#$clean') ||
              hay.endsWith(clean))) {
        return s.name.replaceFirst('#', '');
      }
    }
    return null;
  }

  void _syncClipSelectionForTrackAndSection(
    String trackId,
    String? sectionName,
  ) {
    final clips = arranger.clipsForTrack(trackId);
    if (clips.isEmpty) return;
    final normSec = sectionName?.replaceFirst('#', '').toLowerCase();
    final matched =
        (normSec != null && normSec.isNotEmpty)
            ? clips
                .where(
                  (c) =>
                      _resolveSectionNameForClip(
                        beat: c.startBeat,
                        clipId: c.clipId,
                        label: c.label,
                      )?.toLowerCase() ==
                      normSec,
                )
                .firstOrNull
            : null;
    final target = matched ?? clips.first;
    _selectedClipIds
      ..clear()
      ..add(target.clipId);
    arranger.selectClip(target.clipId, trackId: trackId);
  }

  void _syncDetailEditorForTrack(
    String id, {
    String? sectionName,
    bool switchTabOnClipSelect = false,
  }) {
    final normSec = sectionName?.replaceFirst('#', '').trim().toLowerCase();
    int findIdx<T>(
      List<T> items,
      String Function(T) instOf,
      String Function(T) secOf,
    ) {
      if (normSec != null && normSec.isNotEmpty) {
        final bySec = items.indexWhere(
          (x) =>
              instOf(x) == id &&
              secOf(x).replaceFirst('#', '').toLowerCase() == normSec,
        );
        if (bySec >= 0) return bySec;
      }
      return items.indexWhere((x) => instOf(x) == id);
    }

    final seqIdx = findIdx(
      _lens.melodicSequences,
      (s) => s.instrumentId,
      (s) => s.sectionName,
    );
    final drumIdx = findIdx(
      _lens.drumPatterns,
      (d) => d.instrumentId,
      (d) => d.sectionName,
    );
    final chopIdx = findIdx(
      detailEditor.sampleChops,
      (c) => c.instrumentId,
      (c) => c.sectionName,
    );
    if (seqIdx >= 0) {
      _selectedMelodicSequenceIndex = seqIdx;
      _capturePinnedMelodicAnchor(seqIdx);
    }
    if (drumIdx >= 0) {
      _selectedDrumPatternIndex = drumIdx;
      _capturePinnedDrumAnchor(drumIdx);
    }
    if (chopIdx >= 0) detailEditor.selectSampleChop(chopIdx);
    if (normSec != null &&
        normSec.isNotEmpty &&
        !isPlaying &&
        _telemetry.activeSection != normSec) {
      _telemetry = _telemetry.copyWith(activeSection: normSec);
      telemetryNotifier.value = _telemetry;
    }
    final isPatternTab =
        _activeTab == StudioWorkbenchTab.pianoRoll ||
        _activeTab == StudioWorkbenchTab.drumMatrix ||
        _activeTab == StudioWorkbenchTab.samplerChops;
    if (switchTabOnClipSelect || isPatternTab) {
      if (seqIdx >= 0) {
        _activeTab = StudioWorkbenchTab.pianoRoll;
      } else if (chopIdx >= 0) {
        _activeTab = StudioWorkbenchTab.samplerChops;
      } else if (drumIdx >= 0) {
        _activeTab = StudioWorkbenchTab.drumMatrix;
      } else if (switchTabOnClipSelect) {
        final rawMod =
            _lens.instruments
                .where((i) => i.instrumentId == id)
                .firstOrNull
                ?.moduleType ??
            id;
        final mod = rawMod.toLowerCase(), lowerId = id.toLowerCase();
        final isClapPlugin =
            rawMod == 'Clap' ||
            rawMod == 'ClapPlugin' ||
            mod.contains('tonarack_clap') ||
            mod.contains('clap_plugin') ||
            mod.contains('clapplugin') ||
            mod.contains('.clap') ||
            lowerId.contains('tonarack_clap') ||
            lowerId.contains('clap_plugin') ||
            lowerId.contains('clapplugin');
        final isDrumMod =
            mod.contains('drum') ||
            mod.contains('kick') ||
            mod.contains('snare') ||
            mod.contains('hat') ||
            (!isClapPlugin && (mod == 'clapsynth' || lowerId.contains('clap')));
        _activeTab =
            isDrumMod
                ? StudioWorkbenchTab.drumMatrix
                : ((mod.contains('sample') || mod.contains('chop'))
                    ? StudioWorkbenchTab.samplerChops
                    : StudioWorkbenchTab.pianoRoll);
      }
    }
  }

  // Navigation & Workspace Selection
  void selectWorkbenchTab(StudioWorkbenchTab tab) {
    _activeTab = tab;
    notifyStudioChanged();
  }

  void selectMelodicSequence(int idx, {bool focusScript = true}) {
    _selectedMelodicSequenceIndex = idx;
    _capturePinnedMelodicAnchor(idx);
    if (idx >= 0 && idx < _lens.melodicSequences.length) {
      final seq = _lens.melodicSequences[idx];
      if (seq.instrumentId.isNotEmpty) {
        _selectedInstrumentId = seq.instrumentId;
        _webAudio.setSelectedTrack(seq.instrumentId);
        deviceChain.syncFromLensAndSource(
          _lens,
          _sourceCode,
          selectedTrackId: seq.instrumentId,
        );
        _syncClipSelectionForTrackAndSection(seq.instrumentId, seq.sectionName);
      }
      if (!focusScript) {
        notifyStudioChanged();
        return;
      }
      final line =
          seq.arraySpan.line >= 1
              ? seq.arraySpan.line
              : (resolveScriptLineForUiElement(
                    elementKind: 'pattern_header',
                    trackId: seq.instrumentId,
                  ) ??
                  1);
      focusScriptAtLineAndBroadcast(
        line,
        byteOffset: _lineStartByteOffset(activeFileSourceCode, line),
        trackId: seq.instrumentId,
      );
      return;
    }
    notifyStudioChanged();
  }

  void selectDrumPattern(int idx) {
    _selectedDrumPatternIndex = idx;
    _capturePinnedDrumAnchor(idx);
    if (idx >= 0 && idx < _lens.drumPatterns.length) {
      final drum = _lens.drumPatterns[idx];
      if (drum.instrumentId.isNotEmpty) {
        _selectedInstrumentId = drum.instrumentId;
        _webAudio.setSelectedTrack(drum.instrumentId);
        deviceChain.syncFromLensAndSource(
          _lens,
          _sourceCode,
          selectedTrackId: drum.instrumentId,
        );
        _syncClipSelectionForTrackAndSection(
          drum.instrumentId,
          drum.sectionName,
        );
      }
      final line =
          drum.callSpan.line >= 1
              ? drum.callSpan.line
              : (resolveScriptLineForUiElement(
                    elementKind: 'pattern_header',
                    trackId: drum.instrumentId,
                  ) ??
                  1);
      final byteOff =
          drum.callSpan.endByte > 0
              ? drum.callSpan.startByte
              : _lineStartByteOffset(activeFileSourceCode, line);
      focusScriptAtLineAndBroadcast(
        line,
        byteOffset: byteOff,
        trackId: drum.instrumentId,
      );
      return;
    }
    notifyStudioChanged();
  }

  void selectInstrument(String? id) {
    if (_selectedInstrumentId != id &&
        preferencesVm.hoverInfoNotifier.value.startsWith('Sidechain:')) {
      setHoverInfo('');
    }
    _selectedInstrumentId = id;
    deviceChain.syncFromLensAndSource(_lens, _sourceCode, selectedTrackId: id);
    if (id != null && id.isNotEmpty) {
      _webAudio.setSelectedTrack(id);
      final editingSec = currentEditingSectionName;
      _syncClipSelectionForTrackAndSection(id, editingSec);
      _syncDetailEditorForTrack(id, sectionName: editingSec);
      final decl =
          _activeTrackFile == TonaStudioController.mainWorkspaceFile
              ? _mainSourceDeclarationFocus(id)
              : _resolveTrackDeclarationInActiveFile(id);
      focusScriptAtLineAndBroadcast(
        decl.line,
        byteOffset: decl.byteOffset,
        trackId: id,
      );
      return;
    }
    broadcastLocalPresenceFrame(
      selectedTrackId: id,
      nowMs: _nextUnthrottledPresenceMs(),
    );
    notifyStudioChanged();
  }

  /// Declaration line/byte of track [id] inside `main.tona`, taken from the lens spans.
  ({int line, int? byteOffset}) _mainSourceDeclarationFocus(String id) {
    final inst =
        _lens.instruments.where((i) => i.instrumentId == id).firstOrNull;
    final line =
        (inst != null && inst.declarationSpan.line >= 1)
            ? inst.declarationSpan.line
            : (resolveScriptLineForUiElement(
                  elementKind: 'track_header',
                  trackId: id,
                ) ??
                1);
    final byteOffset =
        (inst != null && inst.declarationSpan.endByte > 0)
            ? inst.declarationSpan.startByte
            : _lineStartByteOffset(_sourceCode, line);
    return (line: line, byteOffset: byteOffset);
  }

  void toggleScaleLock() {
    _scaleLockEnabled = !_scaleLockEnabled;
    notifyStudioChanged();
  }

  void toggleInCodeLineFilter() {
    _inCodeLineFilterEnabled = !_inCodeLineFilterEnabled;
    _recordStudioEvent(<String, dynamic>{
      'event_kind': 'toggle_in_code_line_filter',
      'enabled': _inCodeLineFilterEnabled,
    });
    notifyStudioChanged();
  }

  void dismissStatusBanner() {
    _lastStatusBanner = null;
    notifyStudioChanged();
  }

  void toggleDualStackedDetail() {
    _dualStackedDetailVisible = !_dualStackedDetailVisible;
    notifyStudioChanged();
  }

  void toggleCodeDrawer() {
    _codeDrawerVisible = !_codeDrawerVisible;
    notifyStudioChanged();
  }

  void setCodeDrawerVisible(bool v) {
    _codeDrawerVisible = v;
    notifyStudioChanged();
  }

  static bool _isIdentChar(int cu) =>
      (cu >= 0x41 && cu <= 0x5A) ||
      (cu >= 0x61 && cu <= 0x7A) ||
      (cu >= 0x30 && cu <= 0x39) ||
      cu == 0x5F;
  static bool _isCompletionTokenChar(int cu) =>
      _isIdentChar(cu) || cu == 0x23 || cu == 0x2E;
  static bool _isApplyCompletionTokenChar(int cu) =>
      _isIdentChar(cu) ||
      cu == 0x23 ||
      cu == 0x40 ||
      cu == 0x3A ||
      cu == 0x3F ||
      cu == 0x25;
  static String _stripLeadingDotOrHash(String s) =>
      (s.startsWith('.') || s.startsWith('#')) ? s.substring(1) : s;
  static String _extractCompletionStem(String lower) {
    final s = _stripLeadingDotOrHash(lower);
    for (int i = 0; i < s.length; i++) {
      final cu = s.codeUnitAt(i);
      if (cu == 0x28 || cu == 0x5B || cu == 0x3A) return s.substring(0, i);
    }
    return s;
  }

  static String? _extractDeclaredIdentFromLine(String line) {
    String s = line.trimLeft();
    for (final kw in const <String>['let ', 'synth ', 'drum ', 'effect ']) {
      if (s.startsWith(kw)) {
        s = s.substring(kw.length).trimLeft();
        break;
      }
    }
    if (s.isEmpty) return null;
    final c0 = s.codeUnitAt(0);
    if (!((c0 >= 0x41 && c0 <= 0x5A) ||
        (c0 >= 0x61 && c0 <= 0x7A) ||
        c0 == 0x5F)) {
      return null;
    }
    int end = 1;
    while (end < s.length && _isIdentChar(s.codeUnitAt(end))) {
      end++;
    }
    final rest = s.substring(end).trimLeft();
    return (rest.startsWith('=') && !rest.startsWith('=='))
        ? s.substring(0, end)
        : null;
  }

  static bool _lineDeclaresTrackIdent(String lineText, String ident) {
    if (ident.isEmpty) return false;
    String s = lineText.trimLeft();
    for (final kw in const <String>['let ', 'synth ']) {
      if (s.startsWith(kw)) {
        s = s.substring(kw.length).trimLeft();
        break;
      }
    }
    if (!s.startsWith(ident)) return false;
    return s.length == ident.length ||
        !_isIdentChar(s.codeUnitAt(ident.length));
  }

  static const List<TouchCompletionItem>
  _bootstrapCompletionSeed = <TouchCompletionItem>[
    TouchCompletionItem(
      label: 'PolySynth',
      kind: 'module',
      detail: 'Polyphonic analog synthesizer',
    ),
    TouchCompletionItem(
      label: 'Drum',
      kind: 'module',
      detail: 'Multi-voice drum synthesizer',
    ),
    TouchCompletionItem(
      label: 'Chorus',
      kind: 'module',
      detail: 'Stereo chorus effect',
    ),
    TouchCompletionItem(
      label: 'Reverb',
      kind: 'module',
      detail: 'FDN hall reverb',
    ),
    TouchCompletionItem(
      label: 'Delay',
      kind: 'module',
      detail: 'Tempo-synced stereo delay',
    ),
    TouchCompletionItem(
      label: 'Sample',
      kind: 'module',
      detail: 'Sample player & chopper',
    ),
    TouchCompletionItem(
      label: 'cutoff',
      kind: 'parameter',
      detail: 'Filter cutoff frequency (Hz)',
    ),
    TouchCompletionItem(
      label: 'res',
      kind: 'parameter',
      detail: 'Filter resonance Q (0..1)',
    ),
    TouchCompletionItem(
      label: 'waveform',
      kind: 'parameter',
      detail: 'Oscillator waveform (#saw, #sine, #square)',
    ),
    TouchCompletionItem(
      label: 'detune',
      kind: 'parameter',
      detail: 'Unison detune spread',
    ),
    TouchCompletionItem(
      label: 'mix',
      kind: 'parameter',
      detail: 'Dry/wet mix (0..1)',
    ),
    TouchCompletionItem(
      label: 'rate',
      kind: 'parameter',
      detail: 'Modulation rate (Hz)',
    ),
    TouchCompletionItem(
      label: 'depth',
      kind: 'parameter',
      detail: 'Modulation depth (0..1)',
    ),
    TouchCompletionItem(
      label: 'punch',
      kind: 'parameter',
      detail: 'Drum transient punch (0..1)',
    ),
    TouchCompletionItem(
      label: 'snap',
      kind: 'parameter',
      detail: 'Snare snap amount (0..1)',
    ),
    TouchCompletionItem(
      label: '[x(3, 8)]',
      kind: 'method',
      detail: 'Euclidean rhythm generator',
    ),
    TouchCompletionItem(
      label: '[C4 Eb4 G4 Bb4]',
      kind: 'method',
      detail: 'Play melodic pattern',
    ),
    TouchCompletionItem(
      label: '.lpf(cutoff: 1.2khz)',
      kind: 'method',
      detail: 'Lowpass filter hop',
    ),
    TouchCompletionItem(
      label: '.reverb(0.35)',
      kind: 'method',
      detail: 'Reverb send hop',
    ),
    TouchCompletionItem(
      label: '#minor',
      kind: 'scale',
      detail: 'Natural minor scale',
    ),
    TouchCompletionItem(label: '#dorian', kind: 'scale', detail: 'Dorian mode'),
    TouchCompletionItem(
      label: '#saw',
      kind: 'waveform',
      detail: 'Sawtooth oscillator',
    ),
    TouchCompletionItem(
      label: '#sine',
      kind: 'waveform',
      detail: 'Sine oscillator',
    ),
    TouchCompletionItem(
      label: '#square',
      kind: 'waveform',
      detail: 'Square oscillator',
    ),
    TouchCompletionItem(
      label: '#kick',
      kind: 'kit',
      detail: 'Punchy analog kick',
    ),
    TouchCompletionItem(label: '#snare', kind: 'kit', detail: 'Crisp snare'),
    TouchCompletionItem(
      label: '#hat_closed',
      kind: 'kit',
      detail: 'Closed hi-hat',
    ),
    TouchCompletionItem(
      label: '#clap',
      kind: 'kit',
      detail: 'Layered handclap',
    ),
    TouchCompletionItem(
      label: 'bpm',
      kind: 'keyword',
      detail: 'Project tempo in BPM',
    ),
    TouchCompletionItem(
      label: 'root',
      kind: 'keyword',
      detail: 'Global root note',
    ),
    TouchCompletionItem(
      label: 'scale',
      kind: 'keyword',
      detail: 'Global musical scale',
    ),
  ];

  static const Set<String> _bannedAppendixBTokens = <String>{
    ':=',
    '|>',
    'track',
    'stage',
    '~>',
    'let',
    '>',
    'section',
    'synth',
    'effect',
    'mod',
    'fn',
    'const',
    'test',
    'assert',
    'every',
    'loop',
    'jump',
    'play',
    'arg2',
    'arg3',
    'arg4',
    'arg_count',
    'in_signal',
    'signal_in',
    'param_mod_id',
    'dolby_atmos',
    'decimator',
    'downsample',
    'inharmonicity',
    'partials_count',
    'even_odd',
    'cut',
    'cut:',
    'resonance',
    'resonance:',
    'dec',
    'dec:',
    'att',
    'att:',
    'sus',
    'sus:',
    'rel',
    'rel:',
    'vol',
    'vol:',
    'volume',
    'volume:',
    'level',
    'level:',
    'amp',
    'amp:',
    'duration',
    'duration:',
    'length',
    'length:',
    'len',
    'len:',
    'backend',
    'backend:',
    'retune',
    'retune:',
    'palette',
    'palette:',
    'formant_shift',
    'formant_shift:',
  };

  static List<TouchCompletionItem> _buildDynamicCompletionPool({
    required String source,
    List<ModuleCatalogEntry> modules = const <ModuleCatalogEntry>[],
    List<String> scales = const <String>[],
    List<TonaPresetEntry> presets = const <TonaPresetEntry>[],
  }) {
    final seen = <String>{};
    final pool = <TouchCompletionItem>[];
    void add(String label, String kind, String detail) {
      if (!_bannedAppendixBTokens.contains(label) && seen.add('$kind:$label')) {
        pool.add(TouchCompletionItem(label: label, kind: kind, detail: detail));
      }
    }

    for (final line in source.split('\n')) {
      final ident = _extractDeclaredIdentFromLine(line);
      if (ident != null &&
          !const <String>{'bpm', 'root', 'scale', 'kit'}.contains(ident)) {
        add(ident, 'variable', 'In-scope node `$ident`');
      }
    }
    for (final seed in _bootstrapCompletionSeed) {
      add(seed.label, seed.kind, seed.detail);
    }
    for (final mod in modules) {
      add(mod.canonicalName, 'module', mod.description);
      for (final a in mod.aliases) {
        add(a, 'module', 'Alias for ${mod.canonicalName}: ${mod.description}');
      }
      for (final p in mod.parameters) {
        add(
          p.name,
          'parameter',
          'Parameter on ${mod.canonicalName} (${p.minValue}..${p.maxValue} ${p.unit})',
        );
        for (final a in p.aliases) {
          add(a, 'parameter', 'Alias for ${p.name} on ${mod.canonicalName}');
        }
      }
    }
    for (final s in scales) {
      final t = s.startsWith('#') ? s : '#$s';
      add(t, 'scale', 'Musical scale $t');
    }
    for (final p in presets) {
      final t = p.id.startsWith('#') ? p.id : '#${p.id}';
      add(t, 'preset', p.description);
    }
    return pool;
  }

  static int _editDistance(String a, String b) {
    if ((a.length - b.length).abs() > 2) return 99;
    final dp = List<int>.generate(b.length + 1, (int j) => j);
    for (int i = 0; i < a.length; i++) {
      int prevDiag = dp[0];
      dp[0] = i + 1;
      for (int j = 0; j < b.length; j++) {
        final temp = dp[j + 1];
        final cost = a.codeUnitAt(i) == b.codeUnitAt(j) ? 0 : 1;
        final del = dp[j + 1] + 1;
        final ins = dp[j] + 1;
        final sub = prevDiag + cost;
        dp[j + 1] = math.min(del, math.min(ins, sub));
        prevDiag = temp;
      }
    }
    return dp[b.length];
  }

  /// Computes instant context and fuzzy-autocorrect completions for [source] at [cursorByte].
  static List<TouchCompletionItem> computeInstantCompletions(
    String source,
    int cursorByte, {
    List<ModuleCatalogEntry> modules = const <ModuleCatalogEntry>[],
    List<String> scales = const <String>[],
    List<TonaPresetEntry> presets = const <TonaPresetEntry>[],
  }) {
    final catalogPool = _buildDynamicCompletionPool(
      source: source,
      modules: modules,
      scales: scales,
      presets: presets,
    );
    final safeCursor = cursorByte.clamp(0, source.length);
    final assignedBinding = AutocompleteTrigger.assignmentBindingAt(
      source,
      safeCursor,
    );
    final candidatePool =
        assignedBinding == null
            ? catalogPool
            : _assignmentValuePool(catalogPool, assignedBinding);
    int start = safeCursor;
    while (start > 0 && _isCompletionTokenChar(source.codeUnitAt(start - 1))) {
      start--;
    }
    final rawPrefix = source.substring(start, safeCursor).trim();
    if (rawPrefix.isEmpty) {
      return candidatePool;
    }
    final lower = rawPrefix.toLowerCase();
    final cleanPrefix = _stripLeadingDotOrHash(lower);
    final prefixMatches = <TouchCompletionItem>[];
    final fuzzyMatches = <TouchCompletionItem>[];

    final lastDotIdx = lower.lastIndexOf('.');
    if (lastDotIdx >= 0) {
      final dotQuery = lower.substring(lastDotIdx + 1);
      final dotStarts = <TouchCompletionItem>[];
      final dotContains = <TouchCompletionItem>[];
      for (final (String label, String detail)
          in AutocompleteTrigger.canonicalDotMethodSpecs) {
        if (dotQuery.isEmpty || label.startsWith(dotQuery)) {
          dotStarts.add(
            TouchCompletionItem(label: label, kind: 'method', detail: detail),
          );
        } else if (label.contains(dotQuery)) {
          dotContains.add(
            TouchCompletionItem(label: label, kind: 'method', detail: detail),
          );
        }
      }
      if (dotStarts.isNotEmpty || dotContains.isNotEmpty) {
        return <TouchCompletionItem>[...dotStarts, ...dotContains];
      }
    }

    for (final item in candidatePool) {
      final itemLower = item.label.toLowerCase();
      final itemStem = _extractCompletionStem(itemLower);
      if (lower.startsWith('#') && !itemLower.startsWith('#')) continue;
      if (lower.startsWith('.') && !itemLower.startsWith('.')) continue;

      if (itemLower.startsWith(lower) ||
          (cleanPrefix.isNotEmpty && itemStem.startsWith(cleanPrefix))) {
        prefixMatches.add(item);
      } else if (cleanPrefix.length >= 2 && itemStem.contains(cleanPrefix)) {
        fuzzyMatches.add(item);
      } else if (cleanPrefix.length >= 3) {
        final cmp =
            itemStem.length > cleanPrefix.length + 1
                ? itemStem.substring(0, cleanPrefix.length + 1)
                : itemStem;
        if (_editDistance(cleanPrefix, cmp) <=
            (cleanPrefix.length >= 5 ? 2 : 1)) {
          fuzzyMatches.add(item);
        }
      }
    }
    final combined = <TouchCompletionItem>[...prefixMatches, ...fuzzyMatches];
    return combined.isEmpty ? candidatePool : combined;
  }

  /// Completion kind of module constructors (listed first on an assignment RHS).
  static const String _moduleCompletionKind = 'module';

  /// Reorders [pool] for the right-hand side of `binding = `: module constructors first,
  /// followed by presets and other in-scope bindings (omitting raw parameter names).
  static List<TouchCompletionItem> _assignmentValuePool(
    List<TouchCompletionItem> pool,
    String binding,
  ) {
    final candidates = pool.where(
      (TouchCompletionItem item) =>
          item.label != binding &&
          (item.kind == _moduleCompletionKind ||
              item.kind == 'preset' ||
              item.kind == 'variable'),
    );
    return <TouchCompletionItem>[
      ...candidates.where((item) => item.kind == _moduleCompletionKind),
      ...candidates.where((item) => item.kind != _moduleCompletionKind),
    ];
  }

  /// Converts a UTF-16 [utf16Offset] into [text] (Flutter selection offsets) into the UTF-8 byte
  /// offset Rust expects, flooring offsets that split a surrogate pair.
  static int utf8ByteOffsetOf(String text, int utf16Offset) {
    var safeOffset = utf16Offset.clamp(0, text.length);
    if (safeOffset > 0 &&
        safeOffset < text.length &&
        _isLeadSurrogate(text.codeUnitAt(safeOffset - 1))) {
      safeOffset--;
    }
    return utf8.encode(text.substring(0, safeOffset)).length;
  }

  /// Converts a Rust UTF-8 [byteOffset] into [text] into a safe Flutter UTF-16 code-unit offset
  /// without ever splitting a UTF-16 surrogate pair.
  static int utf16OffsetFromUtf8Byte(String text, int byteOffset) {
    if (byteOffset <= 0 || text.isEmpty) return 0;
    int utf8Count = 0;
    int u16 = 0;
    while (u16 < text.length && utf8Count < byteOffset) {
      final cu = text.codeUnitAt(u16);
      if (cu <= 0x7F) {
        utf8Count += 1;
        u16 += 1;
      } else if (cu <= 0x7FF) {
        if (utf8Count + 2 > byteOffset) break;
        utf8Count += 2;
        u16 += 1;
      } else if (_isLeadSurrogate(cu) && u16 + 1 < text.length) {
        if (utf8Count + 4 > byteOffset) break;
        utf8Count += 4;
        u16 += 2;
      } else {
        if (utf8Count + 3 > byteOffset) break;
        utf8Count += 3;
        u16 += 1;
      }
    }
    return u16.clamp(0, text.length);
  }

  static bool _isLeadSurrogate(int codeUnit) =>
      codeUnit >= _leadSurrogateMin && codeUnit <= _leadSurrogateMax;
  static const int _leadSurrogateMin = 0xD800;
  static const int _leadSurrogateMax = 0xDBFF;

  void selectTrackFile(String path, {bool syncTrackSelection = true}) {
    if (path != _activeTrackFile) {
      flushPendingEditorChanges();
    }
    _activeTrackFile = path;
    if (path == TonaStudioController.mainWorkspaceFile) {
      _workspaceFileSources.putIfAbsent(
        TonaStudioController.mainWorkspaceFile,
        () => _sourceCode,
      );
    } else {
      if (syncTrackSelection &&
          path.startsWith('tracks/') &&
          path.endsWith('.tona')) {
        final stemId = path.substring(
          'tracks/'.length,
          path.length - '.tona'.length,
        );
        final hasTrack =
            arrangementTrackStrips.any((s) => s.trackId == stemId) ||
            _lens.instruments.any((i) => i.instrumentId == stemId);
        if (hasTrack && _selectedInstrumentId != stemId) {
          _selectedInstrumentId = stemId;
          deviceChain.syncFromLensAndSource(
            _lens,
            _sourceCode,
            selectedTrackId: stemId,
          );
          final editingSec = currentEditingSectionName;
          _syncClipSelectionForTrackAndSection(stemId, editingSec);
          _syncDetailEditorForTrack(stemId, sectionName: editingSec);
        }
      }
    }
    _recordStudioEvent(<String, dynamic>{
      'event_kind': 'select_track_file',
      'path': path,
    });
    refreshCompletions(0);
    notifyStudioChanged();
  }

  void selectTrackByIndex(int idx, {String? customTrackFile}) {
    if (preferencesVm.hoverInfoNotifier.value.startsWith('Sidechain:')) {
      setHoverInfo('');
    }
    String? selectedId;
    final strips = arrangementTrackStrips;
    if (idx >= 0 && idx < strips.length) {
      final id = strips[idx].trackId;
      selectedId = id;
      _selectedInstrumentId = id;
      deviceChain.syncFromLensAndSource(
        _lens,
        _sourceCode,
        selectedTrackId: id,
      );
      final editingSec = currentEditingSectionName;
      _syncClipSelectionForTrackAndSection(id, editingSec);
      _syncDetailEditorForTrack(id, sectionName: editingSec);
    } else if (idx >= 0 && idx < _lens.instruments.length) {
      final id = _lens.instruments[idx].instrumentId;
      selectedId = id;
      _selectedInstrumentId = id;
    }
    if (customTrackFile != null) {
      selectTrackFile(customTrackFile, syncTrackSelection: false);
    } else {
      selectTrackFile(
        TonaStudioController.mainWorkspaceFile,
        syncTrackSelection: false,
      );
    }
    if (selectedId != null) {
      _webAudio.setSelectedTrack(selectedId);
      final decl = _resolveTrackDeclarationInActiveFile(selectedId);
      focusScriptAtLineAndBroadcast(
        decl.line,
        byteOffset: decl.byteOffset,
        trackId: selectedId,
      );
    }
  }

  void _syncUiSelectionFromCursor(String activeSrc, int byteOffset, int line) {
    bool matchedSeqOrDrum = false;
    for (int i = 0; i < _lens.melodicSequences.length; i++) {
      final s = _lens.melodicSequences[i];
      if (s.arraySpan.line == line ||
          (s.arraySpan.endByte > 0 &&
              byteOffset >= s.arraySpan.startByte &&
              byteOffset <= s.arraySpan.endByte)) {
        _selectedMelodicSequenceIndex = i;
        _capturePinnedMelodicAnchor(i);
        if (s.instrumentId.isNotEmpty) _selectedInstrumentId = s.instrumentId;
        matchedSeqOrDrum = true;
        break;
      }
    }
    for (int i = 0; i < _lens.drumPatterns.length; i++) {
      final d = _lens.drumPatterns[i];
      if (d.callSpan.line == line ||
          (d.callSpan.endByte > 0 &&
              byteOffset >= d.callSpan.startByte &&
              byteOffset <= d.callSpan.endByte)) {
        _selectedDrumPatternIndex = i;
        _capturePinnedDrumAnchor(i);
        if (d.instrumentId.isNotEmpty) _selectedInstrumentId = d.instrumentId;
        matchedSeqOrDrum = true;
        break;
      }
    }
    for (final inst in _lens.instruments) {
      if (inst.declarationSpan.line == line ||
          (inst.declarationSpan.endByte > 0 &&
              byteOffset >= inst.declarationSpan.startByte &&
              byteOffset <= inst.declarationSpan.endByte) ||
          inst.effects.any((fx) => fx.hopSpan.line == line)) {
        _selectedInstrumentId = inst.instrumentId;
        if (!matchedSeqOrDrum) {
          if (activeMelodicSequence?.instrumentId != inst.instrumentId) {
            final editSec = _normSeqSection(currentEditingSectionName);
            final bySec =
                editSec.isEmpty
                    ? -1
                    : _lens.melodicSequences.indexWhere(
                      (s) =>
                          s.instrumentId == inst.instrumentId &&
                          _normSeqSection(s.sectionName) == editSec,
                    );
            final seqIdx =
                bySec >= 0
                    ? bySec
                    : _lens.melodicSequences.indexWhere(
                      (s) => s.instrumentId == inst.instrumentId,
                    );
            if (seqIdx >= 0) {
              _selectedMelodicSequenceIndex = seqIdx;
              _capturePinnedMelodicAnchor(seqIdx);
            }
          }
          if (activeDrumPattern?.instrumentId != inst.instrumentId) {
            final editSec = _normSeqSection(currentEditingSectionName);
            final bySec =
                editSec.isEmpty
                    ? -1
                    : _lens.drumPatterns.indexWhere(
                      (d) =>
                          d.instrumentId == inst.instrumentId &&
                          _normSeqSection(d.sectionName) == editSec,
                    );
            final drumIdx =
                bySec >= 0
                    ? bySec
                    : _lens.drumPatterns.indexWhere(
                      (d) => d.instrumentId == inst.instrumentId,
                    );
            if (drumIdx >= 0) {
              _selectedDrumPatternIndex = drumIdx;
              _capturePinnedDrumAnchor(drumIdx);
            }
          }
        }
        break;
      }
    }
    final srcLines = activeSrc.split('\n');
    if (line >= 1 && line <= srcLines.length) {
      final lineText = srcLines[line - 1].trimLeft();
      for (int i = 0; i < detailEditor.sampleChops.length; i++) {
        final chop = detailEditor.sampleChops[i];
        if (_lineDeclaresTrackIdent(lineText, chop.instrumentId)) {
          detailEditor.selectSampleChop(i);
          _selectedInstrumentId = chop.instrumentId;
          break;
        }
      }
      if (!matchedSeqOrDrum) {
        for (int i = 0; i < _lens.melodicSequences.length; i++) {
          final s = _lens.melodicSequences[i];
          if (s.instrumentId.isNotEmpty &&
              lineText.startsWith('${s.instrumentId}.${s.methodName}')) {
            _selectedMelodicSequenceIndex = i;
            _selectedInstrumentId = s.instrumentId;
            break;
          }
        }
        for (int i = 0; i < _lens.drumPatterns.length; i++) {
          final d = _lens.drumPatterns[i];
          if (d.instrumentId.isNotEmpty &&
              lineText.startsWith('${d.instrumentId}.${d.methodName}')) {
            _selectedDrumPatternIndex = i;
            _selectedInstrumentId = d.instrumentId;
            break;
          }
        }
      }
      for (final inst in _lens.instruments) {
        if (_lineDeclaresTrackIdent(lineText, inst.instrumentId)) {
          _selectedInstrumentId = inst.instrumentId;
          break;
        }
      }
    }
  }

  void updateCursorOffset(int offset, {String? sourceOverride}) {
    final activeSrc = sourceOverride ?? activeFileSourceCode;
    _cursorByteOffset = offset.clamp(0, activeSrc.length);
    int line = 1;
    int col = 1;
    for (int i = 0; i < _cursorByteOffset && i < activeSrc.length; i++) {
      if (activeSrc.codeUnitAt(i) == 0x0A) {
        line++;
        col = 1;
      } else {
        col++;
      }
    }
    _activeLineNumber = line;
    _syncUiSelectionFromCursor(activeSrc, _cursorByteOffset, line);
    refreshCompletions(_cursorByteOffset, sourceOverride: activeSrc);
    broadcastLocalPresenceFrame(
      cursorLine: line,
      cursorCol: col,
      selectedTrackId: _selectedInstrumentId,
      selectedClipId: activeClipId,
      nowMs: _nextUnthrottledPresenceMs(),
    );
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      collab.sendWsMessage(<String, dynamic>{
        'type': 'update_cursor',
        'peer_id': localPeerId,
        'cursor_byte': utf8ByteOffsetOf(activeSrc, _cursorByteOffset),
        'active_section': _telemetry.activeSection,
        'active_instrument': _selectedInstrumentId,
      });
    }
    notifyStudioChanged();
  }

  void refreshCompletions(int offset, {String? sourceOverride}) {
    final activeSrc = sourceOverride ?? activeFileSourceCode;
    final clampedOffset = offset.clamp(0, activeSrc.length);
    if (!bridge.isNativeFfiBound) {
      _completions = computeInstantCompletions(
        activeSrc,
        clampedOffset,
        modules: _moduleCatalog,
        scales: _supportedScales,
        presets: _presets,
      );
    }
    _dispatchCommand(<String, dynamic>{
      'cmd': 'get_touch_completions',
      'cursor_byte': utf8ByteOffsetOf(activeSrc, clampedOffset),
      'code': activeSrc,
    });
    _completions = _completions
        .where(
          (TouchCompletionItem i) => !_bannedAppendixBTokens.contains(i.label),
        )
        .toList(growable: false);
  }

  String resolveActiveTargetNodeName([String? explicitNode]) {
    if (explicitNode != null &&
        explicitNode.trim().isNotEmpty &&
        explicitNode.trim() != 'global') {
      return explicitNode.trim();
    }
    return selectedInstrumentId ??
        selectedArrangementTrackId ??
        (_lens.instruments.isNotEmpty
            ? _lens.instruments.first.instrumentId
            : 'sub');
  }

  void setLiveNodeParameter(
    String nodeName,
    String paramName,
    double value, {
    int? ccNumber,
  }) {
    if (!value.isFinite) return;
    final targetNode = resolveActiveTargetNodeName(nodeName);
    _webAudio.setNodeParameter(targetNode, paramName, value);
    preferencesViewModel.midiLearnManager.sendFeedbackForParam(
      targetNode,
      paramName,
      value,
    );
    final payload = <String, dynamic>{
      'cmd': 'set_node_parameter',
      'node_name': targetNode,
      'param_name': paramName,
      'value': value,
    };
    if (bridge.isNativeFfiBound) {
      bridge.executeNativeCommandSync(payload);
    } else if (webBridge == null) {
      bridge.nativeExecutor.postCommand(payload);
    }
  }

  static Color parseTrackColorHex(String? rawHex) {
    if (rawHex == null || rawHex.isEmpty) return const Color(0xFF00E5FF);
    final clean = rawHex.trim().replaceFirst('#', '').toUpperCase();
    if (clean.length == 6) {
      final parsed = int.tryParse('FF$clean', radix: 16);
      if (parsed != null) return Color(parsed);
    } else if (clean.length == 8) {
      final parsed = int.tryParse(clean, radix: 16);
      if (parsed != null) return Color(parsed);
    }
    return const Color(0xFF00E5FF);
  }
}
