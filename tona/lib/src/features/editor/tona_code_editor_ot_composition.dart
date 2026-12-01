import 'dart:math' as math;

const int _kUtf16HighSurrogateMin = 0xD800;
const int _kUtf16HighSurrogateMax = 0xDBFF;
const int _kUtf16LowSurrogateMin = 0xDC00;
const int _kUtf16LowSurrogateMax = 0xDFFF;
const int _kMaxIncrementalKeystrokeSpan = 3;

bool _isHighSurrogate(int cu) =>
    cu >= _kUtf16HighSurrogateMin && cu <= _kUtf16HighSurrogateMax;

bool _isLowSurrogate(int cu) =>
    cu >= _kUtf16LowSurrogateMin && cu <= _kUtf16LowSurrogateMax;

int _snapSurrogateBoundary(String text, int offset, {bool forward = true}) {
  final clamped = offset.clamp(0, text.length);
  if (clamped > 0 &&
      clamped < text.length &&
      _isHighSurrogate(text.codeUnitAt(clamped - 1)) &&
      _isLowSurrogate(text.codeUnitAt(clamped))) {
    return forward ? clamped + 1 : clamped - 1;
  }
  return clamped;
}

({int pre, int suf}) _diffBoundsSurrogateSafe(String a, String b) {
  int pre = 0;
  final minLen = math.min(a.length, b.length);
  while (pre < minLen && a.codeUnitAt(pre) == b.codeUnitAt(pre)) {
    pre++;
  }
  if (pre > 0 && _isHighSurrogate(a.codeUnitAt(pre - 1))) {
    pre--;
  }
  int suf = 0;
  while (suf < (a.length - pre) &&
      suf < (b.length - pre) &&
      a.codeUnitAt(a.length - 1 - suf) == b.codeUnitAt(b.length - 1 - suf)) {
    suf++;
  }
  while (suf > 0 &&
      (_isLowSurrogate(a.codeUnitAt(a.length - suf)) ||
          _isLowSurrogate(b.codeUnitAt(b.length - suf)))) {
    suf--;
  }
  return (pre: pre, suf: suf);
}

/// Returns `true` when [prev] -> [next] is a small incremental keystroke burst.
bool isIncrementalKeystrokeEdit(String prev, String next) {
  if (prev == next) return false;
  final bounds = _diffBoundsSurrogateSafe(prev, next);
  final removedLen = prev.length - bounds.pre - bounds.suf;
  final insertedLen = next.length - bounds.pre - bounds.suf;
  return removedLen <= _kMaxIncrementalKeystrokeSpan &&
      insertedLen <= _kMaxIncrementalKeystrokeSpan;
}

/// Re-composes a pending debounced local edit (`baseCode -> localCode`) onto an
/// incoming remote document (`baseCode -> remoteCode`) without splitting UTF-16
/// surrogate pairs, and rebases [localCursor] onto the composed string (`H6`).
({String text, int cursor}) composePendingLocalEditOntoRemoteWithCursor({
  required String baseCode,
  required String localCode,
  required String remoteCode,
  required int localCursor,
}) {
  if (localCode == baseCode) {
    return (
      text: remoteCode,
      cursor: _snapSurrogateBoundary(remoteCode, localCursor),
    );
  }
  if (remoteCode == baseCode) {
    return (
      text: localCode,
      cursor: _snapSurrogateBoundary(localCode, localCursor),
    );
  }
  final lDiff = _diffBoundsSurrogateSafe(baseCode, localCode);
  final lPre = lDiff.pre;
  final lEnd = baseCode.length - lDiff.suf;
  final lRep = localCode.substring(lPre, localCode.length - lDiff.suf);

  final rDiff = _diffBoundsSurrogateSafe(baseCode, remoteCode);
  final rPre = rDiff.pre;
  final rEnd = baseCode.length - rDiff.suf;
  final rRepLen = remoteCode.length - rDiff.suf - rPre;
  final rDelta = rRepLen - (rEnd - rPre);

  int mappedStart = lPre;
  int mappedEnd = lEnd;
  if (rEnd <= lPre) {
    mappedStart = _snapSurrogateBoundary(
      remoteCode,
      lPre + rDelta,
      forward: false,
    );
    mappedEnd = _snapSurrogateBoundary(
      remoteCode,
      (lEnd + rDelta).clamp(mappedStart, remoteCode.length),
    );
  } else if (rPre < lEnd) {
    mappedStart = _snapSurrogateBoundary(remoteCode, rPre + rRepLen);
    mappedEnd = mappedStart;
  } else {
    mappedStart = _snapSurrogateBoundary(
      remoteCode,
      mappedStart,
      forward: false,
    );
    mappedEnd = _snapSurrogateBoundary(
      remoteCode,
      mappedEnd.clamp(mappedStart, remoteCode.length),
    );
  }
  final composed =
      remoteCode.substring(0, mappedStart) +
      lRep +
      remoteCode.substring(mappedEnd);
  final int lRepEnd = lPre + lRep.length;
  int nextCursor;
  if (localCursor < lPre) {
    if (rEnd <= localCursor) {
      nextCursor = localCursor + rDelta;
    } else if (rPre < localCursor) {
      nextCursor = rPre + rRepLen;
    } else {
      nextCursor = localCursor;
    }
  } else if (localCursor <= lRepEnd) {
    nextCursor = mappedStart + (localCursor - lPre);
  } else {
    final int baseOffset = lEnd + (localCursor - lRepEnd);
    final int inRemote;
    if (rEnd <= baseOffset) {
      inRemote = baseOffset + rDelta;
    } else if (rPre < baseOffset) {
      inRemote = rPre + rRepLen;
    } else {
      inRemote = baseOffset;
    }
    if (inRemote >= mappedEnd) {
      nextCursor = inRemote + lRep.length - (mappedEnd - mappedStart);
    } else {
      nextCursor = mappedStart + lRep.length;
    }
  }
  return (text: composed, cursor: _snapSurrogateBoundary(composed, nextCursor));
}
