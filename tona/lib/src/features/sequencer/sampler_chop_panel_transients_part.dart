part of 'sampler_chop_panel.dart';

List<double> _detectSampleTransientsImpl({
  required List<double> peaks,
  required int sliceCount,
  required double sensitivity,
  double startRatio = 0.0,
  double endRatio = 1.0,
}) {
  final count = sliceCount.clamp(1, 64);
  final start = startRatio.clamp(0.0, 0.95);
  final end = endRatio.clamp(start + 0.05, 1.0);
  final winWidth = end - start;
  if (count <= 1) return <double>[start];
  final sens = sensitivity.clamp(0.0, 1.0);
  if (peaks.length < 4 || sens <= 0.02) {
    return List<double>.generate(
      count,
      (int i) => start + (i / count) * winWidth,
      growable: false,
    );
  }

  final n = peaks.length;
  final startBin = (start * (n - 1)).floor().clamp(0, n - 2);
  final endBin = (end * (n - 1)).ceil().clamp(startBin + 1, n - 1);
  final flux = List<double>.filled(n, 0.0);
  double sumFlux = 0.0;
  int binCount = 0;

  for (int k = math.max(1, startBin); k <= endBin; k++) {
    final prev = peaks[k - 1].abs().clamp(0.0, 1.0),
        curr = peaks[k].abs().clamp(0.0, 1.0);
    final onset =
        math.max(0.0, curr * curr - prev * prev) +
        0.35 * math.max(0.0, curr - prev);
    flux[k] = onset;
    sumFlux += onset;
    binCount++;
  }

  if (binCount <= 0 || sumFlux <= 1e-6) {
    return List<double>.generate(
      count,
      (int i) => start + (i / count) * winWidth,
      growable: false,
    );
  }

  final meanFlux = sumFlux / binCount;
  double varSum = 0.0;
  for (int k = math.max(1, startBin); k <= endBin; k++) {
    final d = flux[k] - meanFlux;
    varSum += d * d;
  }
  final stdFlux = math.sqrt(varSum / binCount);
  final threshold = meanFlux + (1.0 - sens) * 1.65 * stdFlux;
  final minGapRatio = math.max(0.015, (winWidth / count) * 0.38);

  final candidates = <({double ratio, double score})>[];
  for (int k = math.max(1, startBin + 1); k < endBin; k++) {
    final val = flux[k];
    if (val >= threshold && val >= flux[k - 1] && val >= flux[k + 1]) {
      final ratio = (k / (n - 1)).clamp(start + minGapRatio, end - minGapRatio);
      candidates.add((ratio: ratio, score: val));
    }
  }
  candidates.sort((a, b) => b.score.compareTo(a.score));

  final chosen = <double>[start];
  final neededOnsets = count - 1;
  for (final cand in candidates) {
    if (chosen.length - 1 >= neededOnsets) break;
    final tooClose = chosen.any(
      (double existing) => (existing - cand.ratio).abs() < minGapRatio,
    );
    if ((end - cand.ratio).abs() >= minGapRatio && !tooClose) {
      chosen.add(cand.ratio);
    }
  }

  while (chosen.length < count) {
    chosen.sort();
    double maxSpan = -1.0;
    double insertAt = start + winWidth * 0.5;
    for (int i = 0; i < chosen.length; i++) {
      final segStart = chosen[i];
      final segEnd = (i + 1 < chosen.length) ? chosen[i + 1] : end;
      final span = segEnd - segStart;
      if (span > maxSpan) {
        maxSpan = span;
        insertAt = segStart + span * 0.5;
      }
    }
    chosen.add(insertAt.clamp(start + 0.005, end - 0.005));
  }

  chosen.sort();
  return chosen;
}
