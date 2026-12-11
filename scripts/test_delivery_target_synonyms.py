"""Rust <-> Python parity for delivery-target genre aliases (`mastering:` / `--target`).

`DeliveryTarget::GENRE_SYNONYMS` in `crates/tonalang/src/analysis/device_translation.rs`
is the single source of truth; `DELIVERY_TARGET_SYNONYMS` in `scripts/audio_signal.py`
must stay byte-for-byte identical so `scripts/analyze_audio.py --target vaporwave` and
`tona-render --analyze --target vaporwave` gate against the same thresholds.
"""

from __future__ import annotations

import re
from pathlib import Path
from typing import Final

import pytest
from audio_signal import (
    DELIVERY_TARGET_SYNONYMS,
    DeliveryTarget,
    parse_delivery_target,
)

REPO_ROOT: Final[Path] = Path(__file__).resolve().parent.parent
RUST_SOURCE: Final[Path] = (
    REPO_ROOT / "crates" / "tonalang" / "src" / "analysis" / "device_translation.rs"
)
RUST_TABLE_START: Final[str] = "pub const GENRE_SYNONYMS"
RUST_TABLE_END: Final[str] = "];"
RUST_ENTRY: Final[re.Pattern[str]] = re.compile(
    r'\(\s*"(?P<alias>[^"]+)"\s*,\s*Self::(?P<variant>[A-Za-z]+)\s*\)'
)
# Rust `PascalCase` variant -> Python `UPPER_SNAKE` member (shared 9-variant enum).
RUST_VARIANT_TO_PY: Final[dict[str, DeliveryTarget]] = {
    "Auto": DeliveryTarget.AUTO,
    "Club": DeliveryTarget.CLUB,
    "Streaming": DeliveryTarget.STREAMING,
    "Mobile": DeliveryTarget.MOBILE,
    "Ambient": DeliveryTarget.AMBIENT,
    "DeepHouse": DeliveryTarget.DEEP_HOUSE,
    "DubTechno": DeliveryTarget.DUB_TECHNO,
    "Lofi": DeliveryTarget.LOFI,
    "BoomBap": DeliveryTarget.BOOM_BAP,
}


def _rust_synonyms() -> dict[str, DeliveryTarget]:
    source = RUST_SOURCE.read_text(encoding="utf-8")
    start = source.index(RUST_TABLE_START)
    end = source.index(RUST_TABLE_END, start)
    table = source[start:end]
    entries = RUST_ENTRY.findall(table)
    assert entries, f"no GENRE_SYNONYMS entries parsed from {RUST_SOURCE}"
    return {alias: RUST_VARIANT_TO_PY[variant] for alias, variant in entries}


def test_python_synonym_table_matches_rust_single_source_of_truth() -> None:
    rust = _rust_synonyms()
    assert rust == DELIVERY_TARGET_SYNONYMS
    assert list(rust) == list(DELIVERY_TARGET_SYNONYMS), "entry order drifted"


def test_aliases_never_shadow_canonical_names_and_are_lowercase() -> None:
    canonical = {target.value for target in DeliveryTarget}
    for alias in DELIVERY_TARGET_SYNONYMS:
        assert alias not in canonical, alias
        assert alias == alias.lower(), alias
        assert alias == alias.strip(), alias


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("club", DeliveryTarget.CLUB),
        ("#club", DeliveryTarget.CLUB),
        (":CLUB", DeliveryTarget.CLUB),
        (" Vaporwave ", DeliveryTarget.LOFI),
        ("lo-fi", DeliveryTarget.LOFI),
        ("hip_hop", DeliveryTarget.BOOM_BAP),
        ("cinematic", DeliveryTarget.AMBIENT),
        ("house", DeliveryTarget.DEEP_HOUSE),
        ("dub", DeliveryTarget.DUB_TECHNO),
        ("pop", DeliveryTarget.STREAMING),
        (DeliveryTarget.MOBILE, DeliveryTarget.MOBILE),
    ],
)
def test_parse_delivery_target_accepts_canonical_and_aliases(
    raw: str | DeliveryTarget, expected: DeliveryTarget
) -> None:
    assert parse_delivery_target(raw) is expected


def test_parse_delivery_target_rejects_unknown_labels_loudly() -> None:
    with pytest.raises(ValueError, match="unknown delivery target 'not_a_genre'"):
        parse_delivery_target("not_a_genre")
