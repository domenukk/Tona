import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/models/tona_unit.dart';

void main() {
  group('TonaUnit.parse', () {
    test('parses canonical suffixes case-insensitively with whitespace', () {
      expect(TonaUnit.parse('hz'), TonaUnit.hz);
      expect(TonaUnit.parse(' Hz '), TonaUnit.hz);
      expect(TonaUnit.parse('kHz'), TonaUnit.khz);
      expect(TonaUnit.parse('ms'), TonaUnit.ms);
      expect(TonaUnit.parse('s'), TonaUnit.seconds);
      expect(TonaUnit.parse('dB'), TonaUnit.db);
      expect(TonaUnit.parse('dBu'), TonaUnit.dbu);
      expect(TonaUnit.parse('%'), TonaUnit.percent);
      expect(TonaUnit.parse('BPM'), TonaUnit.bpm);
      expect(TonaUnit.parse('beats'), TonaUnit.beats);
      expect(TonaUnit.parse('bars'), TonaUnit.bars);
      expect(TonaUnit.parse('st'), TonaUnit.semitones);
      expect(TonaUnit.parse('cents'), TonaUnit.cents);
    });

    test('resolves registered aliases and leading-dot suffixes', () {
      expect(TonaUnit.parse('sec'), TonaUnit.seconds);
      expect(TonaUnit.parse('semitone'), TonaUnit.semitones);
      expect(TonaUnit.parse('semitones'), TonaUnit.semitones);
      expect(TonaUnit.parse('cent'), TonaUnit.cents);
      expect(TonaUnit.parse('ct'), TonaUnit.cents);
      expect(TonaUnit.parse('k'), TonaUnit.khz);
      expect(TonaUnit.parse('.ms'), TonaUnit.ms);
      expect(TonaUnit.parse('.kHz'), TonaUnit.khz);
      expect(TonaUnit.parse('.hz'), TonaUnit.hz);
    });

    test('maps null/empty to normalized and unknown labels to other', () {
      expect(TonaUnit.parse(null), TonaUnit.normalized);
      expect(TonaUnit.parse(''), TonaUnit.normalized);
      expect(TonaUnit.parse('   '), TonaUnit.normalized);
      expect(TonaUnit.parse('samples'), TonaUnit.other);
      expect(TonaUnit.parse('oct'), TonaUnit.other);
    });
  });

  group('TonaUnit.fromToken', () {
    test('matches longest suffix first after ASCII digit', () {
      expect(TonaUnit.fromToken('1420hz'), TonaUnit.hz);
      expect(TonaUnit.fromToken('2.4khz'), TonaUnit.khz);
      expect(TonaUnit.fromToken('-6db'), TonaUnit.db);
      expect(TonaUnit.fromToken('12dbu'), TonaUnit.dbu);
      expect(TonaUnit.fromToken('20ms'), TonaUnit.ms);
      expect(TonaUnit.fromToken('1.5s'), TonaUnit.seconds);
      expect(TonaUnit.fromToken('120BPM'), TonaUnit.bpm);
      expect(TonaUnit.fromToken('2beats'), TonaUnit.beats);
      expect(TonaUnit.fromToken('4bars'), TonaUnit.bars);
      expect(TonaUnit.fromToken('-12st'), TonaUnit.semitones);
      expect(TonaUnit.fromToken('25cents'), TonaUnit.cents);
      expect(TonaUnit.fromToken('50%'), TonaUnit.percent);
      expect(TonaUnit.fromToken(' 2.khz '), TonaUnit.khz);
    });

    test('returns normalized for bare numbers and non-digit prefixes', () {
      expect(TonaUnit.fromToken('0.75'), TonaUnit.normalized);
      expect(TonaUnit.fromToken('hz'), TonaUnit.normalized);
      expect(TonaUnit.fromToken('cutoff_hz'), TonaUnit.normalized);
    });
  });

  group('TonaUnit.formatValue', () {
    test('formats every variant consistently', () {
      expect(TonaUnit.hz.formatValue(440.0), '440 Hz');
      expect(TonaUnit.hz.formatValue(1000.0), '1.0 kHz');
      expect(TonaUnit.hz.formatValue(2450.0), '2.5 kHz');
      expect(TonaUnit.khz.formatValue(3.2), '3.2 kHz');
      expect(TonaUnit.db.formatValue(3.0), '+3.0 dB');
      expect(TonaUnit.db.formatValue(0.0), '0.0 dB');
      expect(TonaUnit.db.formatValue(-6.5), '-6.5 dB');
      expect(TonaUnit.dbu.formatValue(12.0), '12.0 dBu');
      expect(TonaUnit.percent.formatValue(50.0), '50.0%');
      expect(TonaUnit.bpm.formatValue(128.0), '128.0 BPM');
      expect(TonaUnit.ms.formatValue(20.0), '20 ms');
      expect(TonaUnit.ms.formatValue(2.5), '2.5 ms');
      expect(TonaUnit.seconds.formatValue(1.25), '1.25 s');
      expect(TonaUnit.cents.formatValue(-15.0), '-15 cents');
      expect(TonaUnit.semitones.formatValue(7.0), '7 st');
      expect(TonaUnit.beats.formatValue(0.5), '0.50 beats');
      expect(TonaUnit.bars.formatValue(4.0), '4.00 bars');
      expect(TonaUnit.normalized.formatValue(0.75), '0.75');
      expect(TonaUnit.other.formatValue(0.5), '0.50');
    });
  });

  group('TonaUnit properties and shared constants', () {
    test('isFrequency and suppressesNormalizedCatalogUnit are exact', () {
      for (final unit in TonaUnit.values) {
        expect(
          unit.isFrequency,
          unit == TonaUnit.hz || unit == TonaUnit.khz,
          reason: '$unit.isFrequency',
        );
        expect(
          unit.suppressesNormalizedCatalogUnit,
          unit == TonaUnit.ms ||
              unit == TonaUnit.hz ||
              unit == TonaUnit.semitones,
          reason: '$unit.suppressesNormalizedCatalogUnit',
        );
      }
    });

    test('ms and kHz scaling constants match SI factors', () {
      expect(TonaUnit.secondsMinBoundForMsHeuristic, 0.05);
      expect(TonaUnit.secondsMaxBoundForMsHeuristic, 30.0);
      expect(TonaUnit.secondsToMsScale, 1000.0);
      expect(TonaUnit.hzMinMaxBoundForKhzHeuristic, 100.0);
      expect(TonaUnit.hzToKhzThreshold, 1000.0);
      expect(TonaUnit.hzToKhzScale, 0.001);
      expect(TonaUnit.identityScale, 1.0);
    });
  });
}
