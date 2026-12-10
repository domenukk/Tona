#!/usr/bin/env python3
"""Hermetic test and validation suite for Tona skills.

Verifies:
1. Every skill directory in `skills/` contains a valid `SKILL.md` and `README.md`.
2. Frontmatter in `SKILL.md` contains valid YAML with `name` matching folder,
   properly quoted `description` (no unquoted ` #` YAML comment trigger), and
   both positive (`Use when` / `Use for`) and negative (`Don't use` / `Do not use`)
   routing triggers.
3. All skill files (`SKILL.md`, `README.md`, `references/*.md`, and `skills/README.md`)
   are strictly below 1200 lines with zero exceptions.
4. All `README.md` files follow simple, non-marketing style rules, and
   `skills/README.md` indexes every skill directory.
5. Local relative markdown links and backticked skill/reference paths resolve
   within the repository without dead targets.
6. All Tona code snippets within `SKILL.md`, `README.md`, and `references/*.md`
   parse, format canonically, and compile without errors.
"""

from __future__ import annotations

import argparse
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
FRONTMATTER_NAME_KEY: str = "name"
FRONTMATTER_DESC_KEY: str = "description"
SKILL_FILENAME: str = "SKILL.md"
README_FILENAME: str = "README.md"
REFERENCES_DIRNAME: str = "references"
EXTERNAL_URL_PREFIXES: tuple[str, ...] = ("http://", "https://", "mailto:")
TEMPLATE_PATH_CHARS: tuple[str, ...] = ("*", "<", ">")

FENCED_BLOCK_RE: re.Pattern[str] = re.compile(
    r"^([`~]{3,})[^\n]*\n.*?\n\1[ \t]*$", re.DOTALL | re.MULTILINE
)
INLINE_CODE_RE: re.Pattern[str] = re.compile(r"`+[^`\n]+`+")
TONA_SNIPPET_RE: re.Pattern[str] = re.compile(r"```tona\s*\n(.*?)```", re.DOTALL)
YAML_HASH_COMMENT_RE: re.Pattern[str] = re.compile(r"\s#")
YAML_MAPPING_COLON_RE: re.Pattern[str] = re.compile(r":(?:\s|$)")
POSITIVE_TRIGGER_RE: re.Pattern[str] = re.compile(
    r"\buse\s+(?:when|for)\b", re.IGNORECASE
)
NEGATIVE_TRIGGER_RE: re.Pattern[str] = re.compile(
    r"\b(?:don't|do\s+not)\s+use\b", re.IGNORECASE
)
MARKDOWN_LINK_RE: re.Pattern[str] = re.compile(r"\[[^\]]+\]\(([^)]+)\)")
BACKTICK_REF_RE: re.Pattern[str] = re.compile(
    r"`((?:references/[^`\s]+)|(?:\.\./[A-Za-z0-9_.-]+/[^`\s]+)|(?:skills/[^`\s]+))`"
)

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
    matches = TONA_SNIPPET_RE.findall(markdown_content)
    return [m.strip() for m in matches if m.strip()]


def _strip_yaml_quotes(value: str) -> tuple[str, bool, bool]:
    """Returns `(unquoted, is_quoted, has_mismatched_quote)`."""
    if value.startswith(('"', "'")):
        quote = value[0]
        if len(value) >= 2 and value.endswith(quote):
            return value[1:-1], True, False
        return value[1:], False, True
    return value, False, False


def _extract_markdown_target(raw: str) -> str:
    """Strips optional markdown link title (`"..."` / `'...'`) and `<...>` wrapper."""
    trimmed = raw.strip()
    if trimmed.startswith("<"):
        close_idx = trimmed.find(">")
        if close_idx != -1:
            inner = trimmed[1:close_idx].strip()
            # Keep genuine angle-bracket placeholders like `<path>` flagged as skippable.
            if "/" in inner or "." in inner or inner.startswith(EXTERNAL_URL_PREFIXES):
                return inner
            return trimmed
    parts = trimmed.split(None, 1)
    if len(parts) == 2 and parts[1].startswith(('"', "'")):
        return parts[0]
    return trimmed


def _is_skippable_target(target: str) -> bool:
    """Returns True for external links, pure anchors, globs, or placeholders."""
    if not target or target.startswith("#") or target.startswith(EXTERNAL_URL_PREFIXES):
        return True
    return any(ch in target for ch in TEMPLATE_PATH_CHARS)


def _check_resolved_path(
    doc_path: Path, raw_target: str, base_dir: Path, repo_root: Path
) -> str | None:
    """Verifies `raw_target` resolves inside `repo_root` to an existing path."""
    path_part = raw_target.split("#", 1)[0].split("?", 1)[0].strip()
    if _is_skippable_target(path_part):
        return None
    try:
        root_resolved = repo_root.resolve()
        candidate = (base_dir / path_part).resolve()
    except (OSError, RuntimeError) as err:
        return f"{doc_path} contains unresolvable local reference '{raw_target}': {err}"
    if not candidate.is_relative_to(root_resolved):
        return f"{doc_path} links outside repository root: '{raw_target}'"
    if not candidate.exists():
        return f"{doc_path} contains broken local reference: '{raw_target}'"
    return None


def validate_local_links(doc_path: Path, content: str, repo_root: Path) -> list[str]:
    """Validates local markdown links and backticked skill/reference paths."""
    errors: list[str] = []
    prose = FENCED_BLOCK_RE.sub("", content)
    prose_without_code = INLINE_CODE_RE.sub("", prose)
    for match in MARKDOWN_LINK_RE.finditer(prose_without_code):
        raw_target = _extract_markdown_target(match.group(1))
        if _is_skippable_target(raw_target):
            continue
        err = _check_resolved_path(doc_path, raw_target, doc_path.parent, repo_root)
        if err is not None:
            errors.append(err)
    for match in BACKTICK_REF_RE.finditer(prose):
        raw_ref = match.group(1).strip().rstrip(".,;:")
        if _is_skippable_target(raw_ref):
            continue
        base_dir = repo_root if raw_ref.startswith("skills/") else doc_path.parent
        err = _check_resolved_path(doc_path, raw_ref, base_dir, repo_root)
        if err is not None:
            errors.append(err)
    return errors


def _validate_readme_style(readme_path: Path, content: str) -> list[str]:
    """Checks line limit and forbidden marketing buzzwords in a README."""
    errors: list[str] = []
    line_count = len(content.splitlines())
    if line_count >= MAX_FILE_LINE_COUNT:
        errors.append(
            f"{readme_path} exceeds {MAX_FILE_LINE_COUNT} lines ({line_count} lines)"
        )
    lower_readme = content.lower()
    for buzzword in BUZZWORDS_FORBIDDEN:
        if buzzword in lower_readme:
            errors.append(
                f"{readme_path} contains forbidden marketing buzzword: '{buzzword}'"
            )
    return errors


def validate_description(skill_md: Path, desc_val: str) -> list[str]:
    """Validates YAML quoting and positive/negative routing triggers."""
    if not desc_val:
        return [f"{skill_md} frontmatter missing 'description'"]
    unquoted, is_quoted, mismatched_quote = _strip_yaml_quotes(desc_val)
    errors: list[str] = []
    if mismatched_quote:
        errors.append(
            f"{skill_md} frontmatter 'description' has an unclosed opening quote"
        )
    elif not is_quoted:
        if YAML_HASH_COMMENT_RE.search(desc_val):
            errors.append(
                f"{skill_md} frontmatter 'description' contains an unquoted ' #' YAML comment trigger; wrap value in quotes"
            )
        if YAML_MAPPING_COLON_RE.search(desc_val):
            errors.append(
                f"{skill_md} frontmatter 'description' contains an unquoted ': ' YAML mapping separator; wrap value in quotes"
            )
    without_negative = NEGATIVE_TRIGGER_RE.sub("", unquoted)
    if not POSITIVE_TRIGGER_RE.search(without_negative):
        errors.append(
            f"{skill_md} frontmatter 'description' missing positive routing trigger ('Use when...' / 'Use for...')"
        )
    if not NEGATIVE_TRIGGER_RE.search(unquoted):
        errors.append(
            f"{skill_md} frontmatter 'description' missing negative routing trigger (\"Don't use...\" / 'Do not use...')"
        )
    return errors


def audit_skills_index(
    skills_dir: Path, skill_names: list[str], repo_root: Path | None = None
) -> list[str]:
    """Audits top-level `skills/README.md` completeness, style, and links."""
    root = repo_root if repo_root is not None else skills_dir.parent
    index_path = skills_dir / README_FILENAME
    if not index_path.is_file():
        return [f"Missing {index_path}"]
    try:
        content = index_path.read_text(encoding="utf-8")
    except OSError as err:
        return [f"Cannot read {index_path}: {err}"]
    errors = _validate_readme_style(index_path, content)
    errors.extend(validate_local_links(index_path, content, root))
    for name in skill_names:
        expected_link = f"({name}/{SKILL_FILENAME})"
        if expected_link not in content:
            errors.append(
                f"{index_path} does not list skill '{name}' (missing '{expected_link}')"
            )
    return errors


def audit_skill(skill_dir: Path, repo_root: Path | None = None) -> SkillAuditResult:
    """Audits an individual skill directory."""
    root = repo_root if repo_root is not None else skill_dir.parent.parent
    skill_name = skill_dir.name
    errors: list[str] = []

    skill_md = skill_dir / SKILL_FILENAME
    readme_md = skill_dir / README_FILENAME

    has_skill_md = skill_md.is_file()
    has_readme = readme_md.is_file()

    if not has_skill_md:
        errors.append(f"Missing {skill_md}")
    if not has_readme:
        errors.append(f"Missing {readme_md}")

    frontmatter_valid = False
    line_count_ok = True
    snippets: list[str] = []

    if has_skill_md:
        try:
            content = skill_md.read_text(encoding="utf-8")
            line_count = len(content.splitlines())
            if line_count >= MAX_FILE_LINE_COUNT:
                line_count_ok = False
                errors.append(
                    f"{skill_md} exceeds {MAX_FILE_LINE_COUNT} lines ({line_count} lines)"
                )

            fm, remaining = parse_frontmatter(content)
            name_val = fm.get(FRONTMATTER_NAME_KEY, "")
            desc_val = fm.get(FRONTMATTER_DESC_KEY, "")

            if not name_val:
                errors.append(f"{skill_md} frontmatter missing 'name'")
            elif name_val != skill_name:
                errors.append(
                    f"{skill_md} frontmatter name '{name_val}' does not match directory '{skill_name}'"
                )

            desc_errors = validate_description(skill_md, desc_val)
            errors.extend(desc_errors)

            if name_val == skill_name and not desc_errors:
                frontmatter_valid = True

            errors.extend(validate_local_links(skill_md, remaining, root))
            snippets = extract_tona_snippets(remaining)
        except OSError as err:
            errors.append(f"Cannot read {skill_md}: {err}")

    refs_dir = skill_dir / REFERENCES_DIRNAME
    if refs_dir.is_dir():
        for ref_md in sorted(refs_dir.glob("*.md")):
            try:
                ref_content = ref_md.read_text(encoding="utf-8")
                ref_lines = len(ref_content.splitlines())
                if ref_lines >= MAX_FILE_LINE_COUNT:
                    line_count_ok = False
                    errors.append(
                        f"{ref_md} exceeds {MAX_FILE_LINE_COUNT} lines ({ref_lines} lines)"
                    )
                errors.extend(validate_local_links(ref_md, ref_content, root))
                snippets.extend(extract_tona_snippets(ref_content))
            except OSError as err:
                errors.append(f"Cannot read {ref_md}: {err}")

    if has_readme:
        try:
            readme_content = readme_md.read_text(encoding="utf-8")
            if len(readme_content.splitlines()) >= MAX_FILE_LINE_COUNT:
                line_count_ok = False
            errors.extend(_validate_readme_style(readme_md, readme_content))
            errors.extend(validate_local_links(readme_md, readme_content, root))
        except OSError as err:
            errors.append(f"Cannot read {readme_md}: {err}")

    return SkillAuditResult(
        skill_name=skill_name,
        has_skill_md=has_skill_md,
        has_readme=has_readme,
        frontmatter_valid=frontmatter_valid,
        line_count_valid=line_count_ok,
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


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Validate Tona skills frontmatter, links, index, and .tona snippets."
    )
    parser.add_argument(
        "--skip-cargo",
        action="store_true",
        help="Run static skill checks only without invoking cargo test.",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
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
        res = audit_skill(sdir, repo_root=repo_root)
        total_snippets += res.snippets_count
        if res.errors:
            all_clean = False
            print(f"[FAIL] {res.skill_name}:")
            for err in res.errors:
                print(f"       - {err}")
        else:
            passed_skills += 1
            print(f"[PASS] {res.skill_name:<26} (snippets: {res.snippets_count:>2})")

    index_errors = audit_skills_index(
        skills_dir, [d.name for d in skill_subdirs], repo_root=repo_root
    )
    if index_errors:
        all_clean = False
        print("[FAIL] skills/README.md:")
        for err in index_errors:
            print(f"       - {err}")

    print("\n=== SKILLS AUDIT SUMMARY ===")
    print(f"  Total Skills Checked : {total_skills}")
    print(f"  Passed Format / Linters: {passed_skills} / {total_skills}")
    print(f"  Code Snippets Found  : {total_snippets}")

    if not all_clean:
        print("Audit failed with format/linter errors.", file=sys.stderr)
        return 1

    if not args.skip_cargo and not verify_tona_compilation(repo_root):
        print("Tona snippet compilation test failed.", file=sys.stderr)
        return 2

    print("All skills and code snippets passed verification!")
    return 0


if __name__ == "__main__":
    sys.exit(main())
