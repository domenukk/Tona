import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import 'midi_hardware_service.dart';
import 'midi_models.dart';
import 'midi_native_ffi_client.dart';

export 'midi_native_ffi_client.dart' show resolveNativeStudioLibraryCandidates;

final Expando<List<StreamSubscription<List<int>>>> _activeStreamSubscriptions =
    Expando<List<StreamSubscription<List<int>>>>(
      'NativeMidiStreamSubscriptions',
    );
final Expando<NativeMidiFfiClient> _nativeFfiClients =
    Expando<NativeMidiFfiClient>('NativeMidiFfiClients');
final Expando<Timer> _nativePollTimers = Expando<Timer>('NativeMidiPollTimers');
final Expando<bool> _nativePollingEnabled = Expando<bool>(
  'NativeMidiPollingEnabled',
);
final Expando<int> _subscribedInputCounts = Expando<int>(
  'NativeMidiSubscribedInputCounts',
);

/// Polling interval used to drain lock-free incoming `midir` rings on live desktop hosts.
const Duration _kNativeMidiPollInterval = Duration(milliseconds: 4);

void _syncNativePollTimer(PlatformMidiBackend backend) {
  final shouldPoll =
      _nativePollingEnabled[backend] ??
      (backend.enableBackgroundPolling ??
          !Platform.environment.containsKey('FLUTTER_TEST'));
  final inputCount = _subscribedInputCounts[backend] ?? 0;
  final client = _nativeFfiClients[backend];
  if (shouldPoll && inputCount > 0 && client != null && client.isOpen) {
    final existing = _nativePollTimers[backend];
    if (existing == null || !existing.isActive) {
      _nativePollTimers[backend] = Timer.periodic(
        _kNativeMidiPollInterval,
        (_) => pollPlatformMidiEvents(backend),
      );
    }
  } else {
    _nativePollTimers[backend]?.cancel();
    _nativePollTimers[backend] = null;
  }
}

/// Discovers native OS MIDI hardware endpoints via Rust's `midir` C-ABI FFI bridge
/// (subscribing to live hardware inputs and enabling bidirectional controller LED/fader output),
/// with optional ALSA `/proc/asound/seq/clients` and `/dev/snd/midi*` fallback when explicit
/// filesystem paths are passed or the native library is unavailable.
Future<void> initializePlatformMidi(
  PlatformMidiBackend backend, {
  String? seqClientsPath,
  String? devSndDirPath,
  bool? enableBackgroundPolling,
}) async {
  final resolvedPoll =
      enableBackgroundPolling ??
      !Platform.environment.containsKey('FLUTTER_TEST');
  _nativePollingEnabled[backend] = resolvedPoll;
  final hasCustomFsOverrides = seqClientsPath != null || devSndDirPath != null;

  bool boundRustMidir = false;
  if (!hasCustomFsOverrides) {
    final existing = _nativeFfiClients[backend];
    final client =
        (existing != null && existing.isOpen)
            ? existing
            : NativeMidiFfiClient.tryOpen();
    if (client != null) {
      _nativeFfiClients[backend] = client;
      boundRustMidir = true;
      final subscribedInputs = client.subscribeAllInputs();
      final discovered = client.listDevices();
      int totalActiveInputs = subscribedInputs;
      for (final dev in discovered) {
        backend.addDevice(dev);
        if (dev.isInput && dev.isConnected) {
          totalActiveInputs += 1;
        }
      }
      _subscribedInputCounts[backend] =
          subscribedInputs > totalActiveInputs
              ? subscribedInputs
              : totalActiveInputs;
      _syncNativePollTimer(backend);
    }
  }

  if (boundRustMidir && !hasCustomFsOverrides) {
    return;
  }

  if (Platform.isAndroid && seqClientsPath == null && devSndDirPath == null) {
    return;
  }

  try {
    final resolvedSeqPath = seqClientsPath ?? '/proc/asound/seq/clients';
    final seqFile = File(resolvedSeqPath);
    if (seqFile.existsSync()) {
      final content = seqFile.readAsStringSync();
      parseAlsaSeqClients(content, backend);
    }
  } on Object catch (err) {
    debugPrint('[NativeMidiBackend] ALSA seq discovery skipped: $err');
  }

  try {
    final resolvedDevSnd = devSndDirPath ?? '/dev/snd';
    final sndDir = Directory(resolvedDevSnd);
    if (sndDir.existsSync()) {
      final entities = sndDir.listSync(followLinks: false);
      for (final entity in entities) {
        final name =
            entity.uri.pathSegments.isNotEmpty
                ? entity.uri.pathSegments.last
                : entity.path.split('/').last;
        if (name.startsWith('midi')) {
          backend.addDevice(
            MidiDevice(
              id: entity.path,
              name: 'ALSA RawMIDI ($name)',
              manufacturer: 'ALSA',
              isInput: true,
              isOutput: true,
              isConnected: true,
              type: MidiDeviceType.midirNative,
            ),
          );
        }
      }
    }
  } on Object catch (err) {
    debugPrint('[NativeMidiBackend] /dev/snd discovery skipped: $err');
  }
}

/// Returns `true` when [backend] is backed by a live Rust `midir` C-ABI FFI handle.
bool isPlatformMidiFfiBound(PlatformMidiBackend backend) {
  final client = _nativeFfiClients[backend];
  return client != null && client.isOpen;
}

/// Rescans native OS MIDI ports (or opens native `midir` FFI if not yet bound) from a user gesture (`P0-5`).
Future<bool> requestPlatformMidiUserAccess(PlatformMidiBackend backend) async {
  await initializePlatformMidi(
    backend,
    seqClientsPath: backend.seqClientsPath,
    devSndDirPath: backend.devSndDirPath,
    enableBackgroundPolling: backend.enableBackgroundPolling,
  );
  return backend.devices.isNotEmpty || isPlatformMidiFfiBound(backend);
}

/// Synchronously drains queued incoming MIDI NoteOn/NoteOff/CC/PitchBend packets from Rust's
/// lock-free `midir` SPSC rings into [backend], returning the number of dispatched messages.
int pollPlatformMidiEvents(PlatformMidiBackend backend, {int maxEvents = 128}) {
  final client = _nativeFfiClients[backend];
  if (client == null || !client.isOpen) return 0;
  final events = client.pollEvents(maxEvents: maxEvents);
  for (final ev in events) {
    backend.injectRawBytes(
      ev.bytes,
      timestampMs: ev.timestampUs ~/ 1000,
      sourceDevice: ev.portName,
    );
  }
  return events.length;
}

/// Attaches a bidirectional Rust FFI MIDI loopback endpoint on [backend] and registers both
/// input and output [MidiDevice] entries.
({String inputPortId, String outputPortId, String name})?
attachPlatformMidiLoopback(PlatformMidiBackend backend, String name) {
  final existing = _nativeFfiClients[backend];
  final client =
      (existing != null && existing.isOpen)
          ? existing
          : NativeMidiFfiClient.tryOpen();
  if (client == null) return null;
  _nativeFfiClients[backend] = client;
  final pair = client.attachLoopback(name);
  if (pair == null) return null;
  for (final dev in client.listDevices()) {
    backend.addDevice(dev);
  }
  _subscribedInputCounts[backend] = (_subscribedInputCounts[backend] ?? 0) + 1;
  _syncNativePollTimer(backend);
  return (
    inputPortId: pair.inputPortId,
    outputPortId: pair.outputPortId,
    name: pair.name,
  );
}

/// Injects a raw MIDI packet into [inputPortId]'s Rust lock-free SPSC ring.
bool pushPlatformMidiLoopbackInput(
  PlatformMidiBackend backend,
  String inputPortId,
  List<int> bytes, {
  int timestampUs = 0,
}) {
  final client = _nativeFfiClients[backend];
  if (client == null || !client.isOpen) return false;
  return client.pushLoopbackInput(inputPortId, bytes, timestampUs: timestampUs);
}

/// Drains outbound controller LED/fader MIDI feedback packets recorded on [outputPortId].
List<List<int>> drainPlatformMidiLoopbackOutput(
  PlatformMidiBackend backend,
  String outputPortId,
) {
  final client = _nativeFfiClients[backend];
  if (client == null || !client.isOpen) return const <List<int>>[];
  return client.drainLoopbackOutput(outputPortId);
}

/// Parses `/proc/asound/seq/clients` text and registers discovered ALSA MIDI clients.
void parseAlsaSeqClients(String seqClientsText, PlatformMidiBackend backend) {
  for (final rawLine in seqClientsText.split('\n')) {
    final trimmed = rawLine.trim();
    if (!trimmed.startsWith('Client')) continue;
    int i = 6;
    final n = trimmed.length;
    while (i < n &&
        (trimmed.codeUnitAt(i) == 0x20 || trimmed.codeUnitAt(i) == 0x09)) {
      i++;
    }
    if (i == 6 || i >= n) continue;
    final idStart = i;
    while (i < n &&
        trimmed.codeUnitAt(i) >= 0x30 &&
        trimmed.codeUnitAt(i) <= 0x39) {
      i++;
    }
    if (i == idStart) continue;
    final clientId = trimmed.substring(idStart, i);
    while (i < n &&
        (trimmed.codeUnitAt(i) == 0x20 || trimmed.codeUnitAt(i) == 0x09)) {
      i++;
    }
    if (i >= n || trimmed.codeUnitAt(i) != 0x3A) continue;
    i++;
    while (i < n &&
        (trimmed.codeUnitAt(i) == 0x20 || trimmed.codeUnitAt(i) == 0x09)) {
      i++;
    }
    if (i >= n || trimmed.codeUnitAt(i) != 0x22) continue;
    final qEnd = trimmed.indexOf('"', i + 1);
    if (qEnd <= i + 1) continue;
    final clientName = trimmed.substring(i + 1, qEnd);
    i = qEnd + 1;
    while (i < n &&
        (trimmed.codeUnitAt(i) == 0x20 || trimmed.codeUnitAt(i) == 0x09)) {
      i++;
    }
    if (i >= n || trimmed.codeUnitAt(i) != 0x5B) continue;
    final bEnd = trimmed.indexOf(']', i + 1);
    if (bEnd <= i + 1) continue;
    final clientKind = trimmed.substring(i + 1, bEnd);
    if (clientId == '0' && clientName == 'System') {
      continue;
    }
    backend.addDevice(
      MidiDevice(
        id: 'alsa_seq_$clientId',
        name: clientName,
        manufacturer: 'ALSA ($clientKind)',
        isInput: true,
        isOutput: true,
        isConnected: true,
        type: MidiDeviceType.midirNative,
      ),
    );
  }
}

/// Connects a raw MIDI 1.0 byte stream (e.g. from an ALSA `/dev/snd/midi*` character
/// device or virtual FIFO) to [backend], parsing running status, 1/2/3-byte MIDI packets,
/// and dispatching structured [MidiMessage] events.
StreamSubscription<List<int>> connectPlatformMidiByteStream(
  PlatformMidiBackend backend,
  Stream<List<int>> byteStream, {
  String? sourceDevice,
}) {
  final subs =
      _activeStreamSubscriptions[backend] ??= <StreamSubscription<List<int>>>[];
  int runningStatus = 0;
  bool inSysEx = false;
  final packetBuffer = <int>[];
  final sysexBuffer = <int>[];

  int expectedDataBytes(int statusByte) {
    if (statusByte == 0xF2) {
      return 2;
    }
    if (statusByte == 0xF1 || statusByte == 0xF3) {
      return 1;
    }
    final upper = statusByte & 0xF0;
    switch (upper) {
      case 0x80:
      case 0x90:
      case 0xA0:
      case 0xB0:
      case 0xE0:
        return 2;
      case 0xC0:
      case 0xD0:
        return 1;
      default:
        return 0;
    }
  }

  final sub = byteStream.listen(
    (List<int> chunk) {
      final ts = DateTime.now().millisecondsSinceEpoch;
      final resolvedSource = sourceDevice ?? 'ALSA RawMIDI';
      for (final rawByte in chunk) {
        final byte = rawByte & 0xFF;
        if (byte >= 0xF8) {
          // System Real-Time 1-byte message (Clock, Start, Continue, Stop)
          // Interleaves without modifying runningStatus, packetBuffer, or sysexBuffer.
          backend.injectRawBytes(
            <int>[byte],
            timestampMs: ts,
            sourceDevice: resolvedSource,
          );
          continue;
        }
        if (inSysEx) {
          if (byte == 0xF7) {
            sysexBuffer.add(0xF7);
            backend.injectRawBytes(
              List<int>.from(sysexBuffer),
              timestampMs: ts,
              sourceDevice: resolvedSource,
            );
            sysexBuffer.clear();
            inSysEx = false;
            continue;
          }
          if ((byte & 0x80) == 0) {
            sysexBuffer.add(byte);
            continue;
          }
          // Any non-Real-Time status byte (< 0xF8) terminates an open SysEx packet.
          if (sysexBuffer.isNotEmpty) {
            sysexBuffer.add(0xF7);
            backend.injectRawBytes(
              List<int>.from(sysexBuffer),
              timestampMs: ts,
              sourceDevice: resolvedSource,
            );
            sysexBuffer.clear();
          }
          inSysEx = false;
        }
        if (byte == 0xF0) {
          inSysEx = true;
          runningStatus = 0;
          packetBuffer.clear();
          sysexBuffer
            ..clear()
            ..add(0xF0);
          continue;
        }
        if (byte == 0xF7) {
          runningStatus = 0;
          packetBuffer.clear();
          continue;
        }
        if ((byte & 0x80) != 0) {
          runningStatus = byte;
          packetBuffer.clear();
          if (expectedDataBytes(runningStatus) == 0) {
            backend.injectRawBytes(
              <int>[runningStatus],
              timestampMs: ts,
              sourceDevice: resolvedSource,
            );
            runningStatus = 0;
          }
          continue;
        }
        if (runningStatus == 0) {
          continue;
        }
        packetBuffer.add(byte);
        final needed = expectedDataBytes(runningStatus);
        if (packetBuffer.length >= needed) {
          backend.injectRawBytes(
            <int>[runningStatus, ...packetBuffer.take(needed)],
            timestampMs: ts,
            sourceDevice: resolvedSource,
          );
          packetBuffer.clear();
          if ((runningStatus & 0xF0) == 0xF0) {
            runningStatus = 0;
          }
        }
      }
    },
    onError: (Object err) {
      debugPrint('[NativeMidiBackend] Raw MIDI stream error: $err');
    },
  );
  subs.add(sub);
  return sub;
}

/// Logical broadcast target labels routed across all connected hardware MIDI outputs.
const Set<String> _kBroadcastMidiTargetLabels = <String>{
  'MidiClock',
  'StudioMidiOut',
  'AuditionOut',
};

/// Sends raw MIDI bytes (controller LED / motorized-fader feedback) to connected native hardware
/// output endpoints via Rust `midir` FFI.
int sendPlatformMidiBytes(
  PlatformMidiBackend backend,
  List<int> bytes, {
  String? targetDeviceId,
}) {
  if (bytes.isEmpty) return 0;
  final existing = _nativeFfiClients[backend];
  if (existing != null && existing.isOpen) {
    final normalizedTarget =
        (targetDeviceId == null ||
                _kBroadcastMidiTargetLabels.contains(targetDeviceId))
            ? null
            : targetDeviceId;
    return existing.sendBytes(bytes, targetPortId: normalizedTarget);
  }
  return 0;
}

/// Cleans up active native MIDI poll timers, `midir` FFI handles, and byte-stream subscriptions.
void disposePlatformMidi(PlatformMidiBackend backend) {
  final timer = _nativePollTimers[backend];
  if (timer != null) {
    timer.cancel();
    _nativePollTimers[backend] = null;
  }
  _subscribedInputCounts[backend] = 0;
  _nativePollingEnabled[backend] = null;
  final client = _nativeFfiClients[backend];
  if (client != null) {
    client.dispose();
    _nativeFfiClients[backend] = null;
  }
  final subs = _activeStreamSubscriptions[backend];
  if (subs != null) {
    for (final sub in subs) {
      sub.cancel();
    }
    subs.clear();
    _activeStreamSubscriptions[backend] = null;
  }
}
