"""Regression tests for empty/tiny audio in tonal_balance.py and shared DeliveryTarget."""

from __future__ import annotations

import numpy as np
import pytest
from audio_signal import DeliveryTarget
from device_translation import TRANSLATION_THRESHOLDS, TranslationTarget
from tonal_balance import (
    TONAL_THRESHOLDS,
    TonalTarget,
    measure_tonal_balance,
    octave_band_levels_db,
)

SAMPLE_RATE = 48000
EXPECTED_TARGET_COUNT = 9


def test_octave_band_levels_empty_and_tiny_inputs_return_empty_dict() -> None:
    empty = np.array([], dtype=np.float64)
    assert octave_band_levels_db(empty, SAMPLE_RATE) == {}

    single = np.array([0.25], dtype=np.float64)
    assert octave_band_levels_db(single, SAMPLE_RATE) == {}

    tiny = np.array([0.1, -0.1, 0.2, -0.2], dtype=np.float64)
    assert octave_band_levels_db(tiny, SAMPLE_RATE) == {}

    assert octave_band_levels_db(np.ones(1024, dtype=np.float64), 0) == {}


def test_measure_tonal_balance_rejects_empty_and_tiny_buffers_cleanly() -> None:
    with pytest.raises(ValueError, match="non-empty"):
        measure_tonal_balance(np.empty((0, 2), dtype=np.float64), SAMPLE_RATE)

    with pytest.raises(ValueError, match="non-empty"):
        measure_tonal_balance(np.empty((64, 0), dtype=np.float64), SAMPLE_RATE)

    with pytest.raises(ValueError, match="too short"):
        measure_tonal_balance(np.ones((1, 2), dtype=np.float64), SAMPLE_RATE)

    with pytest.raises(ValueError, match="too short"):
        measure_tonal_balance(np.ones((8, 2), dtype=np.float64), SAMPLE_RATE)


def test_delivery_target_is_single_source_of_truth() -> None:
    assert TonalTarget is DeliveryTarget
    assert TranslationTarget is DeliveryTarget
    assert len(DeliveryTarget) == EXPECTED_TARGET_COUNT
    assert set(TONAL_THRESHOLDS.keys()) == set(DeliveryTarget)
    assert set(TRANSLATION_THRESHOLDS.keys()) == set(DeliveryTarget)
    assert DeliveryTarget.DEEP_HOUSE == "deep_house"
    assert DeliveryTarget.DEEP_HOUSE.value == "deep_house"
