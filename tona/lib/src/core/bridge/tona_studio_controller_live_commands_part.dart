part of 'tona_studio_controller.dart';

extension TonaStudioControllerLiveCommandsExt on TonaStudioController {
  /// Resolves a 1-based `bar` or `bar.beat` token (`17`, `17.3`) into cumulative quarter-note beats
  /// across the active song meter map (`SPEC.md` §16.2, `M41.7`).
  double? resolveLiveSongPositionBeat(String rawToken) {
    final trimmed = rawToken.trim();
    if (trimmed.isEmpty) return null;
    final pos = _readSongPosTokenAtStart(trimmed);
    if (pos == null || pos.len != trimmed.length) return null;
    if (pos.isZeroBased) return pos.rawZeroBeats;
    return songTimePosToBeat(bar: pos.bar, beat: pos.beat);
  }

  /// Executes a live console command (`SPEC.md` §16.2) without mutating `.tona` source text.
  void executeLiveCommand(String rawCommand, {double? preEffectiveBeat}) {
    final parts = tokenizeLiveCommand(rawCommand);
    if (parts.isEmpty) return;
    final verb = parts.first.toLowerCase();
    final hasNow = parts.any((String p) => p.toLowerCase() == 'now');
    final bpb = _activeMeterBeatsPerBar > 0.0 ? _activeMeterBeatsPerBar : 4.0;
    final quant =
        hasNow
            ? 0.0
            : LiveSyntaxParser.parse(
              _sourceCode,
              beatsPerBar: bpb,
            ).quantizedBeats;
    final effectiveBeat = math.max(
      preEffectiveBeat ?? 0.0,
      math.max(
        transport.playheadBeat,
        math.max(telemetryNotifier.value.currentBeat, telemetry.currentBeat),
      ),
    );
    switch (verb) {
      case 'play':
        flushPendingCodeEditorSync();
        final mIdx = parts.indexWhere(
          (String p) => p.toLowerCase().startsWith('morph:'),
        );
        double? morphBars;
        if (mIdx >= 0) {
          final rest = parts[mIdx].substring(6).trim();
          final tok =
              rest.isNotEmpty
                  ? rest
                  : (mIdx + 1 < parts.length ? parts[mIdx + 1].trim() : '4');
          final numBuf = StringBuffer();
          for (int i = 0; i < tok.length; i++) {
            final cu = tok.codeUnitAt(i);
            if ((cu >= 0x30 && cu <= 0x39) || cu == 0x2E) {
              numBuf.writeCharCode(cu);
            }
          }
          morphBars = double.tryParse(numBuf.toString()) ?? 4.0;
        }
        final trackTok =
            parts
                .skip(1)
                .where(
                  (String p) =>
                      !p.startsWith('#') &&
                      p.toLowerCase() != 'now' &&
                      !p.toLowerCase().startsWith('morph:') &&
                      !(mIdx >= 0 &&
                          mIdx + 1 < parts.length &&
                          p == parts[mIdx + 1]),
                )
                .firstOrNull;
        final secTok =
            parts.skip(1).where((String p) => p.startsWith('#')).firstOrNull;
        if (trackTok != null && secTok != null) {
          final cleanSec = secTok.substring(1).trim().toLowerCase();
          final secIdx = _lens.sections.indexWhere(
            (s) =>
                s.name.replaceFirst('#', '').trim().toLowerCase() == cleanSec,
          );
          launchClipSlot(trackTok, secIdx >= 0 ? secIdx : 0, now: hasNow);
        } else if (secTok != null && morphBars != null) {
          morphToSection(
            secTok.substring(1),
            morphBars: morphBars,
            quantizedBeats: quant,
          );
        } else if (secTok != null) {
          final cleanSec = secTok.substring(1).trim().toLowerCase();
          final secIdx = _lens.sections.indexWhere(
            (s) =>
                s.name.replaceFirst('#', '').trim().toLowerCase() == cleanSec,
          );
          if (secIdx >= 0) {
            launchScene(secIdx, now: hasNow);
          } else {
            jumpToSection(secTok.substring(1), quantizedBeats: quant);
          }
        } else {
          if (trackTok != null) selectInstrument(trackTok);
          triggerSynchronizedTransport(
            state: CollabTransportSyncState.playing,
            anchorBeat: effectiveBeat,
          );
        }
      case 'stop':
        final trackTok =
            parts
                .skip(1)
                .where((String p) => p.toLowerCase() != 'now')
                .firstOrNull;
        if (trackTok != null && trackTok.isNotEmpty) {
          stopClipTrack(trackTok, now: hasNow);
        } else {
          triggerSynchronizedTransport(
            state: CollabTransportSyncState.stopped,
            anchorBeat: effectiveBeat,
          );
        }
      case 'back':
        backToArrangement(now: hasNow);
        clearActivePunchInFx();
      case 'go':
        final nonNow =
            parts
                .skip(1)
                .where((String p) => p.toLowerCase() != 'now')
                .toList();
        if (nonNow.isEmpty) return;
        final target = nonNow.first;
        if (target.startsWith('#')) {
          jumpToSection(target.substring(1), quantizedBeats: quant);
        } else if (target.startsWith('"') &&
            target.endsWith('"') &&
            target.length >= 2) {
          final markerName =
              target.substring(1, target.length - 1).trim().toLowerCase();
          final matchedMarker =
              store.arrangementSlice?.markers
                  .where((m) => m.label.toLowerCase() == markerName)
                  .firstOrNull;
          if (matchedMarker != null) {
            seekToBeat(matchedMarker.position.value, wrapToLoop: false);
          } else {
            final matchedSec =
                _lens.sections
                    .where(
                      (s) =>
                          s.name.replaceFirst('#', '').trim().toLowerCase() ==
                          markerName,
                    )
                    .firstOrNull;
            if (matchedSec != null) {
              jumpToSection(matchedSec.name, quantizedBeats: quant);
            }
          }
        } else {
          final targetBeat = resolveLiveSongPositionBeat(target);
          if (targetBeat != null) {
            seekToBeat(targetBeat.clamp(0.0, 4096.0), wrapToLoop: false);
          } else {
            final sec =
                _lens.sections
                    .where(
                      (s) =>
                          s.name.replaceFirst('#', '').trim().toLowerCase() ==
                          target.toLowerCase(),
                    )
                    .firstOrNull;
            if (sec != null) jumpToSection(sec.name, quantizedBeats: quant);
          }
        }
      case 'loop':
        final loopArgs =
            parts
                .skip(1)
                .where((String p) => p.toLowerCase() != 'now')
                .toList();
        if (loopArgs.isEmpty) {
          setLoopEnabledLive(!transport.loopEnabled);
          return;
        }
        final arg = loopArgs.first;
        if (arg.toLowerCase() == 'off') {
          setLoopEnabledLive(false);
        } else if (arg.contains('..')) {
          final dots = arg.indexOf('..');
          final sBeat = resolveLiveSongPositionBeat(arg.substring(0, dots));
          final eBeat = resolveLiveSongPositionBeat(arg.substring(dots + 2));
          if (sBeat != null && eBeat != null && eBeat > sBeat) {
            setLoopRegionLive(sBeat, eBeat - sBeat, enabled: true);
          }
        } else if (arg.startsWith('#')) {
          final secName = arg.substring(1).trim().toLowerCase();
          final sec =
              _lens.sections
                  .where(
                    (s) =>
                        s.name.replaceFirst('#', '').trim().toLowerCase() ==
                        secName,
                  )
                  .firstOrNull;
          if (sec != null && sec.durationBeats > 0.0) {
            setLoopRegionLive(sec.startBeat, sec.durationBeats, enabled: true);
          }
        } else if (loopArgs.length >= 2) {
          final sBeat = resolveLiveSongPositionBeat(arg);
          final eBeat = resolveLiveSongPositionBeat(loopArgs[1]);
          if (sBeat != null && eBeat != null && eBeat > sBeat) {
            setLoopRegionLive(sBeat, eBeat - sBeat, enabled: true);
          }
        }
      case 'record':
        final isOff = parts.length > 1 && parts[1].toLowerCase() == 'off';
        final shouldArm = !isOff;
        setSessionRecordArmed(shouldArm);
        setXyMorphRecordArmed(shouldArm);
        final tid =
            selectedInstrumentId ??
            selectedArrangementTrackId ??
            arrangementTrackStrips.firstOrNull?.trackId;
        if (tid != null) {
          final isArmed =
              arrangementTrackStrips
                  .where((s) => s.trackId.toLowerCase() == tid.toLowerCase())
                  .firstOrNull
                  ?.isArmed ??
              (store.mixerSlice?.tracks
                      .where(
                        (t) =>
                            t.name.toLowerCase() == tid.toLowerCase() ||
                            t.id.value.toString() == tid,
                      )
                      .firstOrNull
                      ?.armed ??
                  false);
          if (isArmed != shouldArm) toggleTrackArm(tid);
        }
      default:
        break;
    }
  }
}
