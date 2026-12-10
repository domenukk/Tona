part of 'web_embed_player_card.dart';

/// Copy-on-Write fork lineage metadata (`Track AO.3`).
@immutable
class ForkOriginMetadata {
  const ForkOriginMetadata({
    required this.upstreamSessionHash,
    required this.upstreamChangeId,
    required this.forkedChangeId,
    this.copiedSampleBytes = 0,
  });

  final String upstreamSessionHash, upstreamChangeId, forkedChangeId;
  final int copiedSampleBytes;
}

/// Musical Pull Request ("Remix Proposal") back to upstream (`Track AO.3`).
@immutable
class RemixProposal {
  const RemixProposal({
    required this.proposalId,
    required this.title,
    required this.sourceChangeId,
    required this.targetChangeId,
    required this.modifiedFiles,
    required this.diffLineCount,
  });

  final String proposalId, title, sourceChangeId, targetChangeId;
  final List<String> modifiedFiles;
  final int diffLineCount;
}

/// Share/Deep-link mode in `tona://s/<hash>?mode=<view|fork|embed>` (`Track AO.3`).
enum TonaShareLinkMode {
  view('view'),
  fork('fork'),
  embed('embed');

  const TonaShareLinkMode(this.wireValue);
  final String wireValue;

  static TonaShareLinkMode fromWire(String? raw) {
    for (final m in TonaShareLinkMode.values) {
      if (m.wireValue == raw?.trim().toLowerCase()) return m;
    }
    return TonaShareLinkMode.view;
  }
}

/// Universal Deep Link (`tona://` & `https://`) parser and serializer (`Tracks AO.3 & AT.3`).
@immutable
class TonaDeepLink {
  const TonaDeepLink({
    required this.sessionHash,
    this.revisionChangeId,
    this.trackId,
    this.bar,
    this.beat,
    this.timeSeconds,
    this.pinId,
    this.mode = TonaShareLinkMode.view,
    this.role,
    this.embeddedTonaPayload,
    this.songTitle,
  });

  final String sessionHash;
  final String? revisionChangeId,
      trackId,
      pinId,
      role,
      embeddedTonaPayload,
      songTitle;
  final double? bar, beat, timeSeconds;
  final TonaShareLinkMode mode;

  /// Parses time tokens such as `1m30s`, `1m30.5s`, `01:30`, `1:02:30`, `90s`, or `90`.
  static double? parseTimeSecondsToken(String? raw) {
    if (raw == null) return null;
    final trimmed = raw.trim().toLowerCase();
    if (trimmed.isEmpty) return null;
    if (trimmed.contains(':')) {
      final p = trimmed.split(':').map(double.tryParse).toList();
      if (p.any((v) => v == null)) return null;
      if (p.length == 2) return p[0]! * 60.0 + p[1]!;
      if (p.length == 3) return p[0]! * 3600.0 + p[1]! * 60.0 + p[2]!;
      return null;
    }
    final mIdx = trimmed.indexOf('m');
    if (mIdx > 0 && !trimmed.substring(mIdx + 1).contains('m')) {
      final minPart = trimmed.substring(0, mIdx);
      var secPart = trimmed.substring(mIdx + 1);
      if (secPart.endsWith('s')) {
        secPart = secPart.substring(0, secPart.length - 1);
      }
      final mins = double.tryParse(minPart);
      final secs = secPart.isEmpty ? 0.0 : double.tryParse(secPart);
      if (mins != null && mins >= 0.0 && secs != null && secs >= 0.0) {
        return mins * 60.0 + secs;
      }
      return null;
    }
    if (trimmed.endsWith('s')) {
      return double.tryParse(trimmed.substring(0, trimmed.length - 1));
    }
    return double.tryParse(trimmed);
  }

  static String _stripSessionPrefix(String raw) {
    var clean = raw.trim();
    if (clean.startsWith('#')) clean = clean.substring(1);
    if (clean.startsWith('s=')) clean = clean.substring(2);
    return clean;
  }

  /// Whether this deep link specifies any non-default target (`sessionHash`, `tona`, `rev`, `track`, `bar`, `beat`, `t`, `pin`, or `mode`).
  bool get hasActionableTarget =>
      sessionHash != 'local' ||
      embeddedTonaPayload != null ||
      revisionChangeId != null ||
      trackId != null ||
      bar != null ||
      beat != null ||
      timeSeconds != null ||
      pinId != null ||
      mode != TonaShareLinkMode.view;

  /// Whether this link embeds a self-contained `.tona` song payload (`#tona=<deflate-base64url>`).
  bool get hasEmbeddedSong =>
      embeddedTonaPayload != null && embeddedTonaPayload!.isNotEmpty;

  /// Builds a serverless self-contained `#tona=<payload>` fragment (with optional `&title=...`).
  static String buildEmbeddedSongFragment({
    required String compressedPayload,
    String? title,
  }) {
    final cleanTitle = title?.trim() ?? '';
    final titleSuffix =
        cleanTitle.isNotEmpty
            ? '&title=${Uri.encodeQueryComponent(cleanTitle)}'
            : '';
    return 'tona=${Uri.encodeQueryComponent(compressedPayload)}$titleSuffix';
  }

  /// Extracts a human-readable song title from the top header comment (`// Title — ...`) of a `.tona` script.
  static String? extractSongTitleFromSource(String source) {
    for (final rawLine in source.split('\n').take(6)) {
      final line = rawLine.trim();
      if (line.isEmpty) continue;
      if (line.startsWith('//')) {
        var comment = line.substring(2).trim();
        if (comment.isEmpty ||
            comment.startsWith('===') ||
            comment.startsWith('---')) {
          continue;
        }
        final emDashIdx = comment.indexOf('—');
        final enDashIdx = comment.indexOf(' - ');
        if (emDashIdx > 0) {
          comment = comment.substring(0, emDashIdx).trim();
        } else if (enDashIdx > 0) {
          comment = comment.substring(0, enDashIdx).trim();
        }
        if (comment.isNotEmpty && comment.length <= 64) {
          return comment;
        }
      }
      break;
    }
    return null;
  }

  /// Resolves the target timeline beat at [defaultBpm].
  double? resolveTargetBeat(double defaultBpm, {double beatsPerBar = 4.0}) {
    final safeBpm = defaultBpm.clamp(20.0, 300.0);
    if (timeSeconds != null) {
      return (timeSeconds!.clamp(0.0, double.infinity) / 60.0) * safeBpm;
    }
    if (beat != null) return beat!.clamp(0.0, double.infinity);
    if (bar != null) {
      final safeBpb = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
      return ((bar! - 1.0).clamp(0.0, double.infinity)) * safeBpb;
    }
    return null;
  }

  /// Safely attempts to parse [rawUri] into a [TonaDeepLink], returning null on invalid format.
  static TonaDeepLink? tryParse(String rawUri) {
    try {
      return parse(rawUri);
    } catch (e) {
      debugPrint('[TonaDeepLink.tryParse] Invalid deep link "$rawUri": $e');
      return null;
    }
  }

  /// Parses `tona://s/<hash>?rev=<change_id>&track=<id>&bar=17.1&t=1m30s&mode=<view|fork|embed>`,
  /// `#s=<hash>&track=02_bass&t=1m30s`, or local query strings (`?track=02_bass&t=1m30s`).
  static TonaDeepLink parse(String rawUri) {
    final trimmed = rawUri.trim();
    if (trimmed.isEmpty) return const TonaDeepLink(sessionHash: 'local');
    final qp = <String, String>{};
    String hash = 'local';
    void addFrag(String f) {
      for (final p in f.split('&')) {
        final eq = p.indexOf('=');
        if (eq > 0) {
          qp[Uri.decodeQueryComponent(
            p.substring(0, eq),
          )] = Uri.decodeQueryComponent(p.substring(eq + 1));
        }
      }
    }

    if (trimmed.startsWith('#')) {
      addFrag(trimmed.substring(1));
    } else {
      final uri = Uri.tryParse(trimmed);
      if (uri != null) {
        qp.addAll(uri.queryParameters);
        if (uri.fragment.isNotEmpty) addFrag(uri.fragment);
        if (uri.scheme == 'tona' &&
            uri.host == 's' &&
            uri.pathSegments.isNotEmpty) {
          hash = uri.pathSegments.first;
        } else {
          final sIdx = uri.pathSegments.indexOf('s');
          if (sIdx >= 0 && sIdx + 1 < uri.pathSegments.length) {
            hash = uri.pathSegments[sIdx + 1];
          } else if (uri.pathSegments.isNotEmpty &&
              uri.pathSegments.last.isNotEmpty &&
              !uri.pathSegments.last.contains('.')) {
            hash = uri.pathSegments.last;
          }
        }
      }
    }
    final explicitSession = qp['s'] ?? qp['session'];
    if (explicitSession != null && explicitSession.trim().isNotEmpty) {
      hash = _stripSessionPrefix(explicitSession);
    }
    double? parsedSeconds = parseTimeSecondsToken(qp['t'] ?? qp['time']);
    if (parsedSeconds == null &&
        (qp.containsKey('min') ||
            qp.containsKey('minute') ||
            qp.containsKey('sec') ||
            qp.containsKey('second'))) {
      final mins = double.tryParse(qp['min'] ?? qp['minute'] ?? '0') ?? 0.0;
      final secs = double.tryParse(qp['sec'] ?? qp['second'] ?? '0') ?? 0.0;
      parsedSeconds = mins * 60.0 + secs;
    }
    final parsedBeat = double.tryParse(qp['beat'] ?? '');
    final parsedBar = double.tryParse(qp['bar'] ?? '');
    final rawMode =
        qp['mode'] ??
        ((qp['embed'] == '1' || qp['embed'] == 'true')
            ? 'embed'
            : ((qp['fork'] == '1' || qp['fork'] == 'true') ? 'fork' : null));
    return TonaDeepLink(
      sessionHash: hash,
      revisionChangeId:
          qp['rev']?.trim().isNotEmpty == true ? qp['rev']!.trim() : null,
      trackId:
          qp['track']?.trim().isNotEmpty == true ? qp['track']!.trim() : null,
      bar: parsedBar,
      beat: parsedBeat,
      timeSeconds: parsedSeconds,
      pinId: qp['pin']?.trim().isNotEmpty == true ? qp['pin']!.trim() : null,
      mode: TonaShareLinkMode.fromWire(rawMode),
      role:
          (qp['role']?.trim().isNotEmpty == true)
              ? qp['role']!.trim().toLowerCase()
              : (qp['mode']?.trim().toLowerCase() == 'view'
                  ? 'read_only_viewer'
                  : null),
      embeddedTonaPayload:
          qp['tona']?.trim().isNotEmpty == true ? qp['tona']!.trim() : null,
      songTitle:
          qp['title']?.trim().isNotEmpty == true ? qp['title']!.trim() : null,
    );
  }

  static String _formatSecondsToken(double sec) {
    if ((sec - sec.roundToDouble()).abs() <= 1e-3) return '${sec.round()}';
    var s = sec.toStringAsFixed(2);
    while (s.contains('.') && s.endsWith('0')) {
      s = s.substring(0, s.length - 1);
    }
    return s.endsWith('.') ? s.substring(0, s.length - 1) : s;
  }

  /// Formats back into canonical `tona://s/<hash>?...` URI string.
  String toUriString() {
    final cleanHash = _stripSessionPrefix(sessionHash);
    final parts = <String>[];
    if (revisionChangeId != null && revisionChangeId!.isNotEmpty) {
      parts.add('rev=${Uri.encodeQueryComponent(revisionChangeId!)}');
    }
    if (trackId != null && trackId!.isNotEmpty) {
      parts.add('track=${Uri.encodeQueryComponent(trackId!)}');
    }
    if (bar != null) {
      parts.add('bar=${bar!.toStringAsFixed(1)}');
    } else if (beat != null) {
      parts.add('beat=${beat!.toStringAsFixed(1)}');
    }
    if (timeSeconds != null) {
      final roundedSec = (timeSeconds! * 100.0).round() / 100.0;
      final mins = (roundedSec / 60.0).floor();
      final remSec = math.max(0.0, roundedSec - mins * 60.0);
      final secStr = _formatSecondsToken(remSec);
      parts.add(mins > 0 ? 't=${mins}m${secStr}s' : 't=${secStr}s');
    }
    if (pinId != null && pinId!.isNotEmpty) {
      parts.add('pin=${Uri.encodeQueryComponent(pinId!)}');
    }
    parts.add('mode=${mode.wireValue}');
    return 'tona://s/$cleanHash?${parts.join('&')}';
  }
}

/// First-Class Algebraic `JjMerge<T>` Conflict Cue-Bus Audition Card (`Track AO.2`).
class MusicalConflictAuditionCard extends StatelessWidget {
  const MusicalConflictAuditionCard({
    super.key,
    required this.filePath,
    required this.sideASummary,
    required this.sideBSummary,
    required this.onAuditionSideA,
    required this.onAuditionSideB,
    required this.onKeepSideA,
    required this.onKeepSideB,
  });

  final String filePath, sideASummary, sideBSummary;
  final VoidCallback onAuditionSideA, onAuditionSideB, onKeepSideA, onKeepSideB;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final studioTheme = _resolveEmbedTheme(context);
      final l = _isLightEmbedTheme(studioTheme);
      final amber = l ? const Color(0xFF92400E) : AppConstants.accentAmber;
      final cyan = l ? const Color(0xFF0369A1) : AppConstants.accentCyan;
      final lav = l ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
      final green = l ? const Color(0xFF047857) : AppConstants.statusGreen;
      final teal = l ? const Color(0xFF0F766E) : AppConstants.accentTeal;
      return Container(
        key: const Key('musical_conflict_audition_card'),
        padding: const EdgeInsets.all(10),
        decoration: BoxDecoration(
          color: studioTheme.card,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: amber, width: 0.8),
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Align(
              alignment: Alignment.centerLeft,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: onAuditionSideA,
                child: Container(
                  key: const Key('musical_conflict_header_badge'),
                  height: 22.0,
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: _kEmbedTransparentBadgeDeco,
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.headphones,
                          size: 13,
                          color: amber,
                        ),
                        const SizedBox(width: 5),
                        Flexible(
                          child: Text(
                            'Merge Conflict · $filePath',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const [
                                FontFeature.tabularFigures(),
                              ],
                              color: amber,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(height: 6),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: <Widget>[
                _buildBtn(
                  key: const Key('jj_conflict_audition_side_a_btn'),
                  label: 'Audition Side A ($sideASummary)',
                  color: cyan,
                  onTap: onAuditionSideA,
                ),
                _buildBtn(
                  key: const Key('jj_conflict_audition_side_b_btn'),
                  label: 'Audition Side B ($sideBSummary)',
                  color: lav,
                  onTap: onAuditionSideB,
                ),
                _buildBtn(
                  key: const Key('jj_conflict_keep_a_btn'),
                  label: 'Keep A',
                  color: green,
                  onTap: onKeepSideA,
                ),
                _buildBtn(
                  key: const Key('jj_conflict_keep_b_btn'),
                  label: 'Keep B',
                  color: teal,
                  onTap: onKeepSideB,
                ),
              ],
            ),
          ],
        ),
      );
    },
  );

  Widget _buildBtn({
    required Key key,
    required String label,
    required Color color,
    required VoidCallback onTap,
    VoidCallback? onDoubleTap,
  }) => InkWell(
    key: key,
    onTap:
        () => _embedZeroTap(
          '${identityHashCode(this)}:$key',
          onTap,
          onDoubleTap ?? onAuditionSideA,
        ),
    borderRadius: BorderRadius.circular(5.0),
    child: Container(
      key: Key('jj_conflict_btn_badge_$label'),
      height: 24.0,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.16),
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: color, width: 0.8),
      ),
      child: Center(
        key:
            key == const Key('jj_conflict_audition_side_a_btn')
                ? const Key('jj_conflict_audition_a')
                : null,
        widthFactor: 1.0,
        child: Text(
          label,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            fontWeight: FontWeight.w700,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: color,
          ),
        ),
      ),
    ),
  );
}
