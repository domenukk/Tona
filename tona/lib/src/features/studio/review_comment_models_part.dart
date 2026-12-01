part of 'timeline_ruler_and_markers.dart';

/// Canonical UI element categories for review comment threads (`M8.8`).
abstract final class CommentElementKind {
  static const String codeLine = 'code_line';
  static const String trackHeader = 'track_header';
  static const String arrangementClip = 'arrangement_clip';
  static const String deviceCard = 'device_card';
  static const String patternHeader = 'pattern_header';
  static const String timelineBar = 'timeline_bar';
}

/// Single message inside a collaborative review comment thread (`M8.7`).
class ReviewCommentMessage {
  const ReviewCommentMessage({
    required this.id,
    required this.authorPeerId,
    required this.authorName,
    required this.contentMarkdown,
    required this.timestampMs,
    this.mentionedPeerIds = const <String>[],
  });

  final String id;
  final String authorPeerId;
  final String authorName;
  final String contentMarkdown;
  final int timestampMs;
  final List<String> mentionedPeerIds;

  String get body => contentMarkdown;

  Map<String, Object?> toJson() => <String, Object?>{
    'id': id,
    'author_peer_id': authorPeerId,
    'author_name': authorName,
    'content_markdown': contentMarkdown,
    'timestamp_ms': timestampMs,
    'mentioned_peer_ids': mentionedPeerIds,
  };

  factory ReviewCommentMessage.fromJson(Map<String, dynamic> json) =>
      ReviewCommentMessage(
        id: (json['id'] as String?) ?? '',
        authorPeerId: (json['author_peer_id'] as String?) ?? '',
        authorName: (json['author_name'] as String?) ?? 'Producer',
        contentMarkdown: (json['content_markdown'] as String?) ?? '',
        timestampMs: (json['timestamp_ms'] as num?)?.toInt() ?? 0,
        mentionedPeerIds:
            ((json['mentioned_peer_ids'] as List<dynamic>?) ??
                    const <dynamic>[])
                .map((e) => e.toString())
                .toList(),
      );
}

/// Unified code-line or timeline bar/beat review comment thread stored in `.tona/comments.json` (`M8.7`).
class ReviewCommentThread {
  const ReviewCommentThread({
    required this.id,
    this.sessionHash = 'local',
    this.authorPeerId = 'peer_local',
    required this.authorName,
    this.authorColor = '#00E5FF',
    required this.createdAtMs,
    this.status = 'open',
    this.filePath,
    this.line,
    this.trackId,
    this.barBeat,
    this.elementKind,
    this.elementId,
    this.deviceId,
    this.messages = const <ReviewCommentMessage>[],
  });

  final String id;
  final String sessionHash;
  final String authorPeerId;
  final String authorName;
  final String authorColor;
  final int createdAtMs;
  final String status;
  final String? filePath;
  final int? line;
  final String? trackId;
  final double? barBeat;
  final String? elementKind;
  final String? elementId;
  final String? deviceId;
  final List<ReviewCommentMessage> messages;

  String get author => authorName;
  int get timestamp => createdAtMs;
  bool get isResolved => status.toLowerCase() == 'resolved';
  bool get resolved => isResolved;

  ReviewCommentThread copyWith({
    String? status,
    int? line,
    String? elementKind,
    String? elementId,
    String? deviceId,
    List<ReviewCommentMessage>? messages,
  }) => ReviewCommentThread(
    id: id,
    sessionHash: sessionHash,
    authorPeerId: authorPeerId,
    authorName: authorName,
    authorColor: authorColor,
    createdAtMs: createdAtMs,
    status: status ?? this.status,
    filePath: filePath,
    line: line ?? this.line,
    trackId: trackId,
    barBeat: barBeat,
    elementKind: elementKind ?? this.elementKind,
    elementId: elementId ?? this.elementId,
    deviceId: deviceId ?? this.deviceId,
    messages: messages ?? this.messages,
  );

  Map<String, Object?> toJson() {
    final beat = barBeat ?? 0.0;
    final Map<String, Object?> anchor;
    if (deviceId != null && trackId != null && line == null) {
      anchor = <String, Object?>{
        'type': 'device',
        'track_id': trackId,
        'device_id': deviceId,
        'parameter_name': null,
      };
    } else if (filePath != null && line != null) {
      anchor = <String, Object?>{
        'type': 'code_span',
        'relative_file_path': filePath,
        'start_line': line,
        'end_line': line,
      };
    } else {
      anchor = <String, Object?>{
        'type': 'timeline',
        'start_beat': beat,
        'end_beat': beat + 4.0,
        'track_id': trackId,
      };
    }
    return <String, Object?>{
      'id': id,
      'session_hash': sessionHash,
      'author_peer_id': authorPeerId,
      'author_name': authorName,
      'author_color': authorColor,
      'created_at_ms': createdAtMs,
      'anchor': anchor,
      'anchor_beat': beat,
      'audio_preview_id': null,
      'preview_sha256': null,
      'preview_pcm': const <double>[],
      'file_path': filePath,
      'line': line,
      'track_id': trackId,
      'bar_beat': barBeat,
      'element_kind': elementKind,
      'element_id': elementId,
      'device_id': deviceId,
      'status': status,
      'messages': messages.map((m) => m.toJson()).toList(),
      'awaiting_producer_agent_approval': false,
      'agent_invocation_count': 0,
    };
  }

  factory ReviewCommentThread.fromJson(Map<String, dynamic> json) {
    final anchor = json['anchor'] as Map<String, dynamic>?;
    String? fPath = json['file_path'] as String?;
    int? lineNo = (json['line'] as num?)?.toInt();
    String? tId = json['track_id'] as String?;
    double? bBeat = (json['bar_beat'] as num?)?.toDouble();
    String? devId = json['device_id'] as String?;
    String? elKind = json['element_kind'] as String?;
    final String? elId = json['element_id'] as String?;
    if (anchor != null) {
      final aType = anchor['type'] as String?;
      if (aType == 'code_span') {
        fPath ??= anchor['relative_file_path'] as String?;
        lineNo ??= (anchor['start_line'] as num?)?.toInt();
      } else if (aType == 'timeline') {
        tId ??= anchor['track_id'] as String?;
        bBeat ??= (anchor['start_beat'] as num?)?.toDouble();
      } else if (aType == 'device') {
        tId ??= anchor['track_id'] as String?;
        devId ??= anchor['device_id'] as String?;
      }
    }
    elKind ??=
        devId != null
            ? 'device_card'
            : (bBeat != null
                ? 'timeline_bar'
                : (lineNo != null ? 'code_line' : null));
    return ReviewCommentThread(
      id: (json['id'] as String?) ?? '',
      sessionHash: (json['session_hash'] as String?) ?? 'local',
      authorPeerId: (json['author_peer_id'] as String?) ?? 'peer_local',
      authorName: (json['author_name'] as String?) ?? 'Producer',
      authorColor: (json['author_color'] as String?) ?? '#00E5FF',
      createdAtMs: (json['created_at_ms'] as num?)?.toInt() ?? 0,
      status: (json['status'] as String?) ?? 'open',
      filePath: fPath,
      line: lineNo,
      trackId: tId,
      barBeat: bBeat,
      elementKind: elKind,
      elementId: elId,
      deviceId: devId,
      messages:
          ((json['messages'] as List<dynamic>?) ?? const <dynamic>[])
              .whereType<Map<String, dynamic>>()
              .map(ReviewCommentMessage.fromJson)
              .toList(),
    );
  }
}

class _ReviewCommentsStore {
  String? projectDir;
  final List<ReviewCommentThread> threads = <ReviewCommentThread>[];
  String? activeOpenThreadId;
  int seq = 0;
}

final Expando<_ReviewCommentsStore> _reviewCommentsExpando =
    Expando<_ReviewCommentsStore>('reviewCommentsStore');
