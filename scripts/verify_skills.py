#!/usr/bin/env python3
"""Hermetic test and validation suite for Tona skills.

Verifies:
1. Every skill directory in `skills/` contains a valid `SKILL.md` and `README.md`.
2. Frontmatter in `SKILL.md` contains valid YAML with `name` matching folder and non-empty `description`.
3. All files are strictly below 1200 lines with zero exceptions.
4. All `README.md` files follow simple, non-marketing style rules.
5. All Tona code snippets within `SKILL.md` parse and compile without errors.
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

# --- Constants & Thresholds -----------------------------------------------
MAX_FILE_LINE_COUNT: int = 1200
FRONTMATTER_DELIMITER: str = "---"
FRONTMATTER_NAME_KEY: str = "name:"
FRONTMATTER_DESC_KEY: str = "description:"

BUZZWORDS_FORBIDDEN: tuple[str, ...] = (
    "revolutionary",
    "cutting-edge",
    "game-changing",
    "next-generation",
    "unprecedented",
    "state-of-the-art",
    "seamlessly",
    "unleash",
)


@dataclass(frozen=True)
class SkillAuditResult:
    skill_name: str
    has_skill_md: bool
    has_readme: bool
    frontmatter_valid: bool
    line_count_valid: bool
    snippets_count: int
    errors: list[str]


def parse_frontmatter(content: str) -> tuple[dict[str, str], str]:
    """Extracts YAML frontmatter key-values and remaining markdown content."""
    lines = content.splitlines()
    if not lines or lines[0].strip() != FRONTMATTER_DELIMITER:
        return {}, content

    end_idx = -1
    for i in range(1, len(lines)):
        if lines[i].strip() == FRONTMATTER_DELIMITER:
            end_idx = i
            break

    if end_idx == -1:
        return {}, content

    frontmatter: dict[str, str] = {}
    for line in lines[1:end_idx]:
        if ":" in line:
            key, val = line.split(":", 1)
            frontmatter[key.strip()] = val.strip()

    remaining_content = "\n".join(lines[end_idx + 1 :])
    return frontmatter, remaining_content


def extract_tona_snippets(markdown_content: str) -> list[str]:
    """Finds all fenced ```tona code blocks."""
    pattern = re.compile(r"```tona\s*\n(.*?)```", re.DOTALL)
    matches = pattern.findall(markdown_content)
    return [m.strip() for m in matches if m.strip()]


def audit_skill(skill_dir: Path) -> SkillAuditResult:
    """Audits an individual skill directory."""
    skill_name = skill_dir.name
    errors: list[str] = []

    skill_md = skill_dir / "SKILL.md"
    readme_md = skill_dir / "README.md"

    has_skill_md = skill_md.is_file()
    has_readme = readme_md.is_file()

    if not has_skill_md:
        errors.append(f"Missing {skill_md}")
    if not has_readme:
        errors.append(f"Missing {readme_md}")

    frontmatter_valid = False
    snippets: list[str] = []

    if has_skill_md:
        try:
            content = skill_md.read_text(encoding="utf-8")
            line_count = len(content.splitlines())
            if line_count >= MAX_FILE_LINE_COUNT:
                errors.append(
                    f"{skill_md} exceeds {MAX_FILE_LINE_COUNT} lines ({line_count} lines)"
                )

            fm, remaining = parse_frontmatter(content)
            name_val = fm.get("name", "")
            desc_val = fm.get("description", "")

            if not name_val:
                errors.append(f"{skill_md} frontmatter missing 'name'")
            elif name_val != skill_name:
                errors.append(
                    f"{skill_md} frontmatter name '{name_val}' does not match directory '{skill_name}'"
                )

            desc_ok = False
            if not desc_val:
                errors.append(f"{skill_md} frontmatter missing 'description'")
            elif not (
                (desc_val.startswith('"') and desc_val.endswith('"'))
                or (desc_val.startswith("'") and desc_val.endswith("'"))
            ) and re.search(r"\s#", desc_val):
                errors.append(
                    f"{skill_md} frontmatter 'description' contains an unquoted ' #' YAML comment trigger; wrap value in quotes"
                )
            else:
                desc_ok = True

            if name_val and desc_ok and name_val == skill_name:
                frontmatter_valid = True

            snippets = extract_tona_snippets(remaining)
        except OSError as err:
            errors.append(f"Cannot read {skill_md}: {err}")

    if has_readme:
        try:
            readme_content = readme_md.read_text(encoding="utf-8")
            readme_lines = len(readme_content.splitlines())
            if readme_lines >= MAX_FILE_LINE_COUNT:
                errors.append(
                    f"{readme_md} exceeds {MAX_FILE_LINE_COUNT} lines ({readme_lines} lines)"
                )

            # Check for forbidden buzzwords
            lower_readme = readme_content.lower()
            for buzzword in BUZZWORDS_FORBIDDEN:
                if buzzword in lower_readme:
                    errors.append(
                        f"{readme_md} contains forbidden marketing buzzword: '{buzzword}'"
                    )
        except OSError as err:
            errors.append(f"Cannot read {readme_md}: {err}")

    return SkillAuditResult(
        skill_name=skill_name,
        has_skill_md=has_skill_md,
        has_readme=has_readme,
        frontmatter_valid=frontmatter_valid,
        line_count_valid=len(errors) == 0,
        snippets_count=len(snippets),
        errors=errors,
    )


def verify_tona_compilation(repo_root: Path) -> bool:
    """Invokes cargo test to compile all code snippets extracted from skills."""
    print("Running Rust Tona compiler verification test on skills...")
    base_cargo_cmd = [
        "cargo",
        "test",
        "-p",
        "tonalang",
        "--test",
        "skills_verification_test",
        "-j",
        "4",
        "--",
        "--test-threads",
        "2",
    ]
    flock_bin = shutil.which("flock")
    cargo_cmd = (
        [
            flock_bin,
            str(Path(tempfile.gettempdir()) / "tona-build.lock"),
            *base_cargo_cmd,
        ]
        if flock_bin is not None
        else base_cargo_cmd
    )
    try:
        proc = subprocess.run(
            cargo_cmd,
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            check=False,
        )
        if proc.returncode != 0:
            print("Cargo test failed:\n", proc.stdout, proc.stderr, file=sys.stderr)
            return False
        print(proc.stdout)
        return True
    except (OSError, subprocess.SubprocessError) as err:
        print(f"Failed to execute cargo test: {err}", file=sys.stderr)
        return False


def main() -> int:
    repo_root = Path(__file__).resolve().parent.parent
    skills_dir = repo_root / "skills"

    if not skills_dir.is_dir():
        print(f"Error: {skills_dir} not found", file=sys.stderr)
        return 1

    print(f"Auditing skills in {skills_dir}...")
    skill_subdirs = sorted(
        [d for d in skills_dir.iterdir() if d.is_dir() and not d.name.startswith(".")]
    )

    total_skills = len(skill_subdirs)
    passed_skills = 0
    total_snippets = 0
    all_clean = True

    for sdir in skill_subdirs:
        res = audit_skill(sdir)
        total_snippets += res.snippets_count
        if res.errors:
            all_clean = False
            print(f"[FAIL] {res.skill_name}:")
            for err in res.errors:
                print(f"       - {err}")
        else:
            passed_skills += 1
            print(f"[PASS] {res.skill_name:<26} (snippets: {res.snippets_count:>2})")

    print("\n=== SKILLS AUDIT SUMMARY ===")
    print(f"  Total Skills Checked : {total_skills}")
    print(f"  Passed Format / Linters: {passed_skills} / {total_skills}")
    print(f"  Code Snippets Found  : {total_snippets}")

    if not all_clean:
        print("Audit failed with format/linter errors.", file=sys.stderr)
        return 1

    # Now verify that the Rust test suite validates all snippets
    if not verify_tona_compilation(repo_root):
        print("Tona snippet compilation test failed.", file=sys.stderr)
        return 2

    print("All skills and code snippets passed verification!")
    return 0


if __name__ == "__main__":
    sys.exit(main())
