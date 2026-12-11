"""Unit tests for `verify_skills.py` frontmatter, link, reference, and index guardrails."""

from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path
from types import ModuleType


def _load_verify_skills() -> ModuleType:
    module_path = Path(__file__).resolve().parent / "verify_skills.py"
    spec = importlib.util.spec_from_file_location("verify_skills", module_path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules["verify_skills"] = module
    spec.loader.exec_module(module)
    return module


verify_skills = _load_verify_skills()

VALID_DESC = (
    "Guide for demo skill tasks. "
    "Use when testing skill validation. "
    "Don't use for unrelated workflows."
)


def _create_skill(
    root: Path,
    name: str = "demo_skill",
    description: str = VALID_DESC,
    body: str = "# Demo\n\nSee `references/guide.md`.\n",
    readme: str = "# Demo\n\nPlain reference documentation.\n",
    ref_content: str | None = "# Guide\n\n```tona\nbpm: 120\n```\n",
) -> Path:
    skill_dir = root / "skills" / name
    skill_dir.mkdir(parents=True, exist_ok=True)
    (skill_dir / "SKILL.md").write_text(
        f"---\nname: {name}\ndescription: {description}\n---\n\n{body}",
        encoding="utf-8",
    )
    (skill_dir / "README.md").write_text(readme, encoding="utf-8")
    if ref_content is not None:
        refs = skill_dir / "references"
        refs.mkdir(exist_ok=True)
        (refs / "guide.md").write_text(ref_content, encoding="utf-8")
    return skill_dir


class VerifySkillsTests(unittest.TestCase):
    def test_valid_skill_and_reference_snippet_pass(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            skill_dir = _create_skill(root)
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertEqual(res.errors, [])
            self.assertTrue(res.frontmatter_valid)
            self.assertEqual(res.snippets_count, 1)

    def test_rejects_missing_positive_trigger(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            skill_dir = _create_skill(
                root,
                description="Guide for demo tasks. Don't use for unrelated work.",
            )
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertFalse(res.frontmatter_valid)
            self.assertTrue(any("positive routing trigger" in e for e in res.errors))

    def test_rejects_missing_negative_trigger(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            skill_dir = _create_skill(
                root,
                description="Guide for demo tasks. Use when authoring demos.",
            )
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertFalse(res.frontmatter_valid)
            self.assertTrue(any("negative routing trigger" in e for e in res.errors))

    def test_unquoted_hash_rejected_and_quoted_hash_accepted(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            raw = "Covers #[audio_node]. Use when writing DSP. Don't use for songs."
            bad = _create_skill(root, name="bad_hash", description=raw)
            good = _create_skill(root, name="good_hash", description=f'"{raw}"')
            self.assertTrue(
                any(
                    "YAML comment trigger" in e
                    for e in verify_skills.audit_skill(bad, root).errors
                )
            )
            self.assertEqual(verify_skills.audit_skill(good, root).errors, [])

    def test_rejects_broken_markdown_and_backtick_refs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            body = (
                "Broken md [link](references/missing.md) and "
                "broken ref `references/nope.md` and "
                "broken repo ref `skills/missing/SKILL.md`.\n"
            )
            skill_dir = _create_skill(root, body=body)
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertEqual(len(res.errors), 3)

    def test_ignores_external_globs_placeholders_and_fenced_blocks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            body = (
                "See [web](https://example.com), [anchor](#top), "
                "`references/*.md`, `skills/<name>/SKILL.md`, and "
                "`references/guide.md#section`.\n\n"
                "```markdown\n"
                "[ignored](references/does_not_exist.md) `references/fake.md`\n"
                "```\n"
            )
            skill_dir = _create_skill(root, body=body)
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertEqual(res.errors, [])

    def test_rejects_path_escaping_repo_root(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            outside = Path(tmp) / "secret.md"
            outside.write_text("outside", encoding="utf-8")
            skill_dir = _create_skill(root, body="Bad [escape](../../../secret.md).\n")
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertTrue(any("outside repository root" in e for e in res.errors))

    def test_audit_skills_index_detects_unlisted_skill(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _create_skill(root, name="alpha")
            _create_skill(root, name="beta")
            index = root / "skills" / "README.md"
            index.write_text(
                "# Skills\n\n- [alpha](alpha/SKILL.md)\n", encoding="utf-8"
            )
            errs = verify_skills.audit_skills_index(
                root / "skills", ["alpha", "beta"], repo_root=root
            )
            self.assertEqual(len(errs), 1)
            self.assertIn("beta", errs[0])

    def test_audit_reference_file_broken_link_caught(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            skill_dir = _create_skill(
                root,
                ref_content="# Guide\n\nSee [other](missing_peer.md).\n",
            )
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertTrue(any("missing_peer.md" in e for e in res.errors))
            self.assertTrue(res.line_count_valid)

    def test_rejects_unquoted_colon_mapping_and_unclosed_quote(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            raw = "Mode: demo. Use when testing. Don't use for prod."
            bad_colon = _create_skill(root, name="bad_colon", description=raw)
            good_colon = _create_skill(root, name="good_colon", description=f'"{raw}"')
            unclosed = _create_skill(root, name="unclosed", description=f'"{raw}')
            self.assertTrue(
                any(
                    "YAML mapping separator" in e
                    for e in verify_skills.audit_skill(bad_colon, root).errors
                )
            )
            self.assertEqual(verify_skills.audit_skill(good_colon, root).errors, [])
            self.assertTrue(
                any(
                    "unclosed opening quote" in e
                    for e in verify_skills.audit_skill(unclosed, root).errors
                )
            )

    def test_do_not_use_when_does_not_satisfy_positive_trigger(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            skill_dir = _create_skill(
                root,
                description="Guide for demos. Do not use when editing Rust.",
            )
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertFalse(res.frontmatter_valid)
            self.assertTrue(any("positive routing trigger" in e for e in res.errors))

    def test_handles_link_titles_queries_inline_code_and_nested_fences(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            body = (
                'See [titled](references/guide.md "Guide title"), '
                "[queried](references/guide.md?raw=1#sec), "
                "and inline `[example](references/not_real.md)`.\n\n"
                "````markdown\n"
                "```tona\n"
                "bpm: 120\n"
                "```\n"
                "[nested](references/still_ignored.md)\n"
                "````\n"
            )
            skill_dir = _create_skill(root, body=body)
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertEqual(res.errors, [])

    def test_rejects_symlink_and_absolute_and_backtick_escape(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            outside = Path(tmp) / "outside.md"
            outside.write_text("secret", encoding="utf-8")
            skill_dir = _create_skill(
                root,
                body=(
                    "Symlink [s](references/leak.md), "
                    f"abs [a]({outside}), "
                    "backtick `../../../outside.md`.\n"
                ),
            )
            (skill_dir / "references" / "leak.md").symlink_to(outside)
            res = verify_skills.audit_skill(skill_dir, repo_root=root)
            self.assertEqual(
                sum("outside repository root" in e for e in res.errors),
                3,
                res.errors,
            )


if __name__ == "__main__":
    unittest.main()
