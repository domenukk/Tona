#ifndef TONBAND_H
#define TONBAND_H

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Maximum block size supported by the pool without reallocation.
 */
#define MAX_FRAMES 1024

/**
 * Maximum channels supported by the pool for pre-allocation.
 */
#define MAX_CHANNELS 4

/**
 * The default reference frequency for tuning (A4 = 440Hz).
 */
#define DEFAULT_REFERENCE_FREQUENCY 440.0

/**
 * Maximum BPM for estimation.
 */
#define MAX_BPM 240.0

/**
 * Minimum BPM for estimation.
 */
#define MIN_BPM 30.0

/**
 * Maximum pitch shift range for granular module in semitones.
 */
#define GRANULAR_PITCH_RANGE 240.0

/**
 * Maximum storage size: 16MB
 */
#define STORAGE_SIZE ((16 * 1024) * 1024)

/**
 * Storage header size
 */
#define HEADER_SIZE 64

/**
 * Sample table entry size
 */
#define SAMPLE_ENTRY_SIZE 32

/**
 * Maximum number of samples (one per pad)
 */
#define MAX_SAMPLES 128

/**
 * Sample table total size
 */
#define SAMPLE_TABLE_SIZE (MAX_SAMPLES * SAMPLE_ENTRY_SIZE)

/**
 * Offset where sample data begins
 */
#define SAMPLE_DATA_OFFSET (HEADER_SIZE + SAMPLE_TABLE_SIZE)

/**
 * Per-pad recording capacity in frames (stereo i16 = 4 bytes/frame)
 */
#define MAX_RECORDING_FRAMES (512 * 1024)

/**
 * Offset where the retroactive audio ring buffer lives (after all pad sample slots)
 * 32 pads * 512K frames * 4 bytes = 67,108,864 bytes of sample data
 */
#define RETRO_RING_OFFSET (SAMPLE_DATA_OFFSET + ((MAX_SAMPLES * MAX_RECORDING_FRAMES) * 4))

/**
 * Ring buffer duration in seconds
 */
#define RETRO_RING_DURATION_SECS 40

/**
 * Ring buffer size in bytes: 40 seconds * 44100 Hz * 4 bytes/frame (stereo i16)
 */
#define RETRO_RING_SIZE ((RETRO_RING_DURATION_SECS * 44100) * 4)

/**
 * Storage format version
 */
#define VERSION 1

#define MIN_WEIGHT_FOR_PARALLEL_LAYER 16

/**
 * Maximum number of automatable parameters per node.
 * Determines the size of the stack-allocated parameter slice arrays.
 */
#define MAX_NODE_PARAMS 32

/**
 * Maximum number of simultaneous streaming voices.
 */
#define MAX_STREAM_VOICES 16

/**
 * Voice sample queue capacity (16384 in no_std embedded builds, 32768 in std host builds).
 */
#ifdef TONBAND_NO_STD
#define VOICE_QUEUE_CAPACITY 16384
#else
#define VOICE_QUEUE_CAPACITY 32768
#endif

#define RECORD_QUEUE_CAPACITY 32768

#define COMMAND_QUEUE_CAPACITY 1024

#define DISK_STREAM_BLOCK_SIZE 4096

/**
 * The number of MIDI notes.
 */
#define NUM_MIDI_NOTES 128

/**
 * `DEFAULT_MAX_GRAINS_LIMIT` constant (16 in no_std embedded builds, 1024 in std host builds).
 */
#ifdef TONBAND_NO_STD
#define DEFAULT_MAX_GRAINS_LIMIT 16
#else
#define DEFAULT_MAX_GRAINS_LIMIT 1024
#endif

/**
 * `DEFAULT_MAX_GRAINS_LIMIT_U32` constant.
 */
#define DEFAULT_MAX_GRAINS_LIMIT_U32 ((uint32_t)DEFAULT_MAX_GRAINS_LIMIT)

/**
 * `DEFAULT_MAX_GRAINS_LIMIT_F32` constant.
 */
#define DEFAULT_MAX_GRAINS_LIMIT_F32 ((float)DEFAULT_MAX_GRAINS_LIMIT)

/**
 * Default threshold for absolute thresholding in YIN.
 */
#define DEFAULT_YIN_THRESHOLD 0.15

/**
 * MIDI protocol event.
 */
typedef struct MidiEvent MidiEvent;

/**
 * Sample metadata stored in the sample table.
 */
typedef struct SampleInfo SampleInfo;

/**
 * MIDI event with sample-accurate timing.
 */
typedef struct TimedMidiEvent TimedMidiEvent;

/**
 * Opaque real-time Tonband audio engine handle.
 */
typedef struct TonbandEngine TonbandEngine;

/**
 * Create a new TonbandEngine.
 * # Safety
 * The caller must ensure that the returned pointer is eventually destroyed by calling `tonband_engine_destroy`.
 */
struct TonbandEngine *tonband_engine_create(uintptr_t hardware_channels,
                                            double sample_rate);

/**
 * Destroy a TonbandEngine.
 * # Safety
 * The caller must ensure that the pointer is valid and was created by `tonband_engine_create`.
 */
void tonband_engine_destroy(struct TonbandEngine *engine);

/**
 * Process audio.
 * # Safety
 * The caller must ensure that `engine` is valid, and `output` and `input` point to valid buffers of sufficient size.
 */
int32_t tonband_engine_process(struct TonbandEngine *engine,
                               float *output,
                               uintptr_t output_len,
                               const float *input,
                               uintptr_t input_len);

/**
 * Poll the garbage collection queue to free memory allocated by custom messages.
 * # Safety
 * The caller must ensure that `engine` is valid.
 */
int32_t tonband_engine_poll_gc(struct TonbandEngine *engine);

/**
 * Update a parameter.
 * # Safety
 * The caller must ensure that `engine` is valid, `node_id_bytes` points to 16 bytes, and `param_name` is a valid null-terminated string.
 */
int32_t tonband_engine_update_param(struct TonbandEngine *engine,
                                    const uint8_t *node_id_bytes,
                                    const char *param_name,
                                    float value);

/**
 * Set transport playing state.
 * # Safety
 * The caller must ensure that `engine` is valid.
 */
int32_t tonband_engine_set_playing(struct TonbandEngine *engine, bool playing);

/**
 * Set transport tempo.
 * # Safety
 * The caller must ensure that `engine` is valid.
 */
int32_t tonband_engine_set_tempo(struct TonbandEngine *engine, float tempo);

#ifdef __cplusplus
}  // extern "C"
#endif

#endif  // TONBAND_H
