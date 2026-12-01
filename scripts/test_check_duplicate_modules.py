"""Behavioral and Gate R tests for `scripts/check_duplicate_modules.py`."""

from __future__ import annotations

from pathlib import Path

from check_duplicate_modules import (
    CRATE_MODULE_DOCS_REL,
    MODULES_MOD_REL,
    REGISTRY_MAIN_REL,
    REGISTRY_SUBDIR_REL,
    REPO_ROOT,
    WORKSPACE_MODULE_DOCS_REL,
    normalize_ident,
    run_audit,
    scan_conflict_marker_lines,
)


def _write_clean_synthetic_repo(root: Path) -> None:
    """Create a minimal clean synthetic repository layout satisfying all 6 checks."""
    modules_mod = root / MODULES_MOD_REL
    modules_mod.parent.mkdir(parents=True, exist_ok=True)
    modules_mod.write_text(
        "pub mod names {\n"
        '    pub const MODULE_POLY_SYNTH: &str = "PolySynth";\n'
        '    pub const MODULE_LADDER_FILTER: &str = "LadderFilter";\n'
        '    pub const PARAM_CUTOFF: &str = "cutoff";\n'
        '    pub const PARAM_FREQ: &str = "freq";\n'
        "}\n",
        encoding="utf-8",
    )

    registry_main = root / REGISTRY_MAIN_REL
    registry_main.parent.mkdir(parents=True, exist_ok=True)
    registry_main.write_text(
        "pub struct ModuleDescriptor {\n"
        "    pub name: &'static str,\n"
        "    pub category: &'static str,\n"
        "}\n"
        "fn register_all(reg: &mut ModuleRegistry) {\n"
        "    reg.register(ModuleDescriptor {\n"
        "        name: MODULE_POLY_SYNTH,\n"
        '        category: "synth",\n'
        '        aliases: &["polysaw", "lead_synth"],\n'
        '        parameter_aliases: &[(PARAM_FREQ, PARAM_CUTOFF), ("res", "resonance")],\n'
        '        macro_parameters: &["cutoff", "resonance"],\n'
        '        description: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/modules/poly_synth.md")),\n'
        "        factory: || Box::new(PolySynthNode::new(16)),\n"
        "    });\n"
        "}\n",
        encoding="utf-8",
    )

    registry_ext = root / REGISTRY_SUBDIR_REL / "extended.rs"
    registry_ext.parent.mkdir(parents=True, exist_ok=True)
    registry_ext.write_text(
        "fn register_ext(reg: &mut ModuleRegistry) {\n"
        "    reg.register(ModuleDescriptor {\n"
        "        name: MODULE_LADDER_FILTER,\n"
        '        category: "filter",\n'
        '        aliases: &["transistor_ladder"],\n'
        '        parameter_aliases: &[("drive_db", "drive")],\n'
        '        macro_parameters: &["cutoff", "drive"],\n'
        '        description: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/modules/ladder_filter.md")),\n'
        "        factory: || Box::new(LadderFilterNode::default()),\n"
        "    });\n"
        "}\n",
        encoding="utf-8",
    )

    for doc_name in ("poly_synth.md", "ladder_filter.md"):
        doc_body = f"# {doc_name}\n\nReference module documentation.\n"
        for rel_dir in (WORKSPACE_MODULE_DOCS_REL, CRATE_MODULE_DOCS_REL):
            doc_path = root / rel_dir / doc_name
            doc_path.parent.mkdir(parents=True, exist_ok=True)
            doc_path.write_text(doc_body, encoding="utf-8")


def test_normalize_ident_matches_rust_eq_ident_normalized() -> None:
    assert normalize_ident("MonoMaker") == "monomaker"
    assert normalize_ident("mono_maker") == "monomaker"
    assert normalize_ident("mono-maker") == "monomaker"
    assert normalize_ident("  Ping_Pong-Delay ") == "pingpongdelay"


def test_clean_synthetic_repo_passes(tmp_path: Path) -> None:
    _write_clean_synthetic_repo(tmp_path)
    report = run_audit(tmp_path)
    assert report.ok, report.errors
    assert report.module_count == 2
    assert report.doc_count == 2


def test_gate_r_catches_duplicate_module_constant_and_registration(
    tmp_path: Path,
) -> None:
    _write_clean_synthetic_repo(tmp_path)
    modules_mod = tmp_path / MODULES_MOD_REL
    modules_mod.write_text(
        modules_mod.read_text(encoding="utf-8").replace(
            "}\n", '    pub const MODULE_POLY_SYNTH_DUP: &str = "Poly_Synth";\n}\n'
        ),
        encoding="utf-8",
    )
    ext = tmp_path / REGISTRY_SUBDIR_REL / "extended.rs"
    ext.write_text(
        ext.read_text(encoding="utf-8")
        + "\nfn dup(reg: &mut ModuleRegistry) {\n"
        + "    reg.register(ModuleDescriptor {\n"
        + "        name: MODULE_POLY_SYNTH,\n"
        + '        category: "synth",\n'
        + "        aliases: &[],\n"
        + "        parameter_aliases: &[],\n"
        + "        macro_parameters: &[],\n"
        + '        description: "dup",\n'
        + "        factory: || Box::new(PolySynthNode::new(8)),\n"
        + "    });\n}\n",
        encoding="utf-8",
    )
    report = run_audit(tmp_path)
    assert not report.ok
    assert any("Duplicate canonical MODULE_* value" in e for e in report.errors)
    assert any("duplicate module registration `PolySynth`" in e for e in report.errors)


def test_gate_r_catches_alias_collisions_shadowing_and_redundant_self_alias(
    tmp_path: Path,
) -> None:
    _write_clean_synthetic_repo(tmp_path)
    ext = tmp_path / REGISTRY_SUBDIR_REL / "extended.rs"
    ext.write_text(
        ext.read_text(encoding="utf-8").replace(
            'aliases: &["transistor_ladder"]',
            'aliases: &["ladder_filter", "poly_saw", "PolySynth", "x", "x"]',
        ),
        encoding="utf-8",
    )
    report = run_audit(tmp_path)
    assert not report.ok
    assert any(
        "redundant spelling-only alias `ladder_filter`" in e for e in report.errors
    )
    assert any(
        "collides with alias `polysaw` on `PolySynth`" in e for e in report.errors
    )
    assert any("shadows canonical module `PolySynth`" in e for e in report.errors)
    assert any("duplicate alias `x` on same module" in e for e in report.errors)


def test_gate_r_catches_conflicting_param_alias_and_duplicate_macro(
    tmp_path: Path,
) -> None:
    _write_clean_synthetic_repo(tmp_path)
    ext = tmp_path / REGISTRY_SUBDIR_REL / "extended.rs"
    ext.write_text(
        ext.read_text(encoding="utf-8")
        .replace(
            'parameter_aliases: &[("drive_db", "drive")]',
            'parameter_aliases: &[("freq", "cutoff"), ("freq", "resonance")]',
        )
        .replace(
            'macro_parameters: &["cutoff", "drive"]',
            'macro_parameters: &["cutoff", "cut_off"]',
        ),
        encoding="utf-8",
    )
    report = run_audit(tmp_path)
    assert not report.ok
    assert any("conflicting parameter alias `freq`" in e for e in report.errors)
    assert any("duplicate macro_parameters entry `cut_off`" in e for e in report.errors)


def test_gate_r_catches_module_doc_drift_and_missing_doc(tmp_path: Path) -> None:
    _write_clean_synthetic_repo(tmp_path)
    (tmp_path / CRATE_MODULE_DOCS_REL / "poly_synth.md").write_text(
        "# Drifted copy\n", encoding="utf-8"
    )
    (tmp_path / CRATE_MODULE_DOCS_REL / "ladder_filter.md").unlink()
    report = run_audit(tmp_path)
    assert not report.ok
    assert any("Module doc drift" in e for e in report.errors)
    assert any("missing from `crates/tonband/docs/modules`" in e for e in report.errors)
    assert any("missing included doc" in e for e in report.errors)


def test_gate_r_catches_merge_conflict_markers_without_markdown_hr_false_positive(
    tmp_path: Path,
) -> None:
    _write_clean_synthetic_repo(tmp_path)
    # Setext Markdown heading (`=======`) without `<<<<<<<`/`>>>>>>>` is NOT a conflict.
    (tmp_path / "README.md").write_text(
        "Heading\n=======\n\nClean text.\n", encoding="utf-8"
    )
    assert scan_conflict_marker_lines(["Heading", "=======", "Body"]) == []
    assert run_audit(tmp_path).ok

    start_marker = "<" * 7 + " HEAD"
    mid_marker = "=" * 7
    end_marker = ">" * 7 + " branch"
    (tmp_path / "Cargo.toml").write_text(
        f'[package]\n{start_marker}\nname = "a"\n{mid_marker}\nname = "b"\n{end_marker}\n',
        encoding="utf-8",
    )
    report = run_audit(tmp_path)
    assert not report.ok
    assert any(
        "Cargo.toml:2: unresolved Git merge conflict marker" in e for e in report.errors
    )


def test_live_repository_passes_all_duplicate_module_and_parity_gates() -> None:
    report = run_audit(REPO_ROOT)
    assert report.ok, "\n".join(report.errors)
    assert report.module_count >= 140
    assert report.doc_count >= 150
