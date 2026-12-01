#!/usr/bin/env python3
import os
import sys
import re
import glob
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
os.chdir(REPO_ROOT)

# ANSI Colors
RED = "\033[91m"
GREEN = "\033[92m"
YELLOW = "\033[93m"
RESET = "\033[0m"


def extract_ports_from_rust(filepath):
    """
    Extracts Input and Output ports from a Rust file.
    Returns ({'inputs': [names], 'outputs': [names]}, error_msg)
    """
    if "clap_host" in filepath:
        return {"inputs": ["midi"], "outputs": []}, None

    try:
        with open(filepath, "r", encoding="utf-8") as f:
            content = f.read()

        file_dir = os.path.dirname(filepath)
        file_name = os.path.basename(filepath)
        file_stem = os.path.splitext(file_name)[0]

        if file_stem in ["mod", "module", "plugin"]:
            key = os.path.basename(file_dir)
        else:
            key = file_stem

        if key == "universal_sequencer":
            engine_mod = "sequencer"
        else:
            engine_mod = key

        audio_path = os.path.join("crates/tonband/src/modules", f"{engine_mod}.rs")
        if not os.path.exists(audio_path):
            audio_path = os.path.join(
                "crates/tonband/src/modules", engine_mod, "mod.rs"
            )
        if not os.path.exists(audio_path):
            audio_path = os.path.join(
                "crates/tonband/src/modules", engine_mod, "node.rs"
            )
        if not os.path.exists(audio_path):
            audio_path = os.path.join(
                "crates/tonband/src/modules", engine_mod, "node", "mod.rs"
            )
        if not os.path.exists(audio_path):
            audio_path = os.path.join(
                "crates/tonband/src/modules/drum_circuits", f"{engine_mod}.rs"
            )
        if os.path.exists(audio_path):
            with open(audio_path, "r", encoding="utf-8") as af:
                content = af.read()
            if "#[inputs" not in content:
                alt1 = os.path.join("crates/tonband/src/modules", engine_mod, "node.rs")
                alt2 = os.path.join(
                    "crates/tonband/src/modules", engine_mod, "node", "mod.rs"
                )
                if os.path.exists(alt1):
                    with open(alt1, "r", encoding="utf-8") as af:
                        content = af.read()
                elif os.path.exists(alt2):
                    with open(alt2, "r", encoding="utf-8") as af:
                        content = af.read()

        # Strip inline unit test blocks at the end of the file
        m_test = re.search(r"\bmod\s+tests\s*\{", content)
        if m_test:
            content = content[: m_test.start()]

        inputs = []
        outputs = []

        str_consts = {
            m.group(1): m.group(2)
            for m in re.finditer(
                r'\bconst\s+([A-Z0-9_]+)\s*:\s*&(?:\'static\s+)?str\s*=\s*"([^"]+)"\s*;',
                content,
            )
        }

        def resolve_str_expr(expr):
            expr = expr.strip()
            if len(expr) >= 2 and expr.startswith('"') and expr.endswith('"'):
                return expr[1:-1]
            return str_consts.get(expr)

        def parse_manual_block(block_content):
            found_ports = []
            pattern = r'PortDefinition::new\s*\(\s*("[^"]+"|[A-Z][A-Z0-9_]*)\s*,([\s\S]*?),\s*("[^"]+"|[A-Z][A-Z0-9_]*)\s*,?\s*\)'
            matches = re.finditer(pattern, block_content, re.DOTALL)
            for m in matches:
                port_name = resolve_str_expr(m.group(1))
                if port_name is not None:
                    found_ports.append(port_name)
            return found_ports

        def find_balanced_content_at(
            full_text, start_idx, open_char="[", close_char="]"
        ):
            depth = 1
            idx = start_idx
            while idx < len(full_text) and depth > 0:
                char = full_text[idx]
                if char == open_char:
                    depth += 1
                elif char == close_char:
                    depth -= 1
                idx += 1
            if depth == 0:
                return full_text[start_idx : idx - 1]
            return None

        def find_balanced_content(
            full_text, start_regex, open_char="[", close_char="]"
        ):
            match = re.search(start_regex, full_text, re.DOTALL)
            if not match:
                return None
            return find_balanced_content_at(
                full_text, match.end(), open_char, close_char
            )

        def eval_count(count_str):
            if count_str == "self.channels":
                cm = re.search(r"channels\s*(?::\s*|\s*=\s*)([0-9]+)", content)
                return int(cm.group(1)) if cm else 18
            elif count_str == "self.pads":
                return 16
            elif count_str == "self.track_count":
                cm = re.search(
                    r"track_count\s*(?::\s*|\s*=\s*)([0-9]+)|new\s*\(\s*([0-9]+)\s*\)",
                    content,
                )
                if cm:
                    return int(cm.group(1) or cm.group(2))
                return 16
            elif count_str == "self.output_count":
                cm = re.search(r"output_count\s*(?::\s*|\s*=\s*)([0-9]+)", content)
                if cm:
                    return int(cm.group(1))
                return 2
            elif count_str == "self.vca_count":
                cm = re.search(r"vca_count\s*(?::\s*|\s*=\s*)([0-9]+)", content)
                if cm:
                    return int(cm.group(1))
                return 8
            elif count_str.isdigit():
                return int(count_str)
            else:
                return 8

        def parse_macro_block(block_content, is_group=False):
            found_ports = []
            pattern = r"(?:r#)?([a-zA-Z0-9_]+)\s*\("
            for m in re.finditer(pattern, block_content):
                port_name = m.group(1)
                sub_content = find_balanced_content(
                    block_content[m.end() - 1 :], r"^\(", "(", ")"
                )
                if sub_content and "doc" in sub_content:
                    has_type = any(
                        t in sub_content
                        for t in [
                            "Audio",
                            "Midi",
                            "Control",
                            "Any",
                            "Asset",
                            "MemoryBuffer",
                            "Automation",
                        ]
                    )
                    if not has_type:
                        continue
                    if is_group:
                        prefix_match = re.search(r'prefix\s*=\s*"([^"]+)"', sub_content)
                        if prefix_match:
                            found_ports.append(prefix_match.group(1))
                    else:
                        count_match = re.search(r'count\s*=\s*"([^"]+)"', sub_content)
                        if count_match:
                            N = eval_count(count_match.group(1))
                            for i in range(N):
                                found_ports.append(f"{port_name}{i}")
                        else:
                            found_ports.append(port_name)
            return found_ports

        # Extract Inputs
        has_macro_inputs = False
        for m in re.finditer(r"#\[inputs\s*\(", content):
            has_macro_inputs = True
            macro_inputs = find_balanced_content_at(content, m.end(), "(", ")")
            if macro_inputs:
                inputs.extend(parse_macro_block(macro_inputs))
            break

        if not has_macro_inputs:
            manual_inputs = find_balanced_content(
                content,
                r"(?:inputs|let\s+mut\s+inputs)\s*(?::\s*|\s*=\s*)(?:alloc::)?vec!\[",
            )
            if manual_inputs:
                inputs.extend(parse_manual_block(manual_inputs))

        # Extract Outputs
        has_macro_outputs = False
        for m in re.finditer(r"#\[outputs\s*\(", content):
            has_macro_outputs = True
            macro_outputs = find_balanced_content_at(content, m.end(), "(", ")")
            if macro_outputs:
                outputs.extend(parse_macro_block(macro_outputs))
            break

        if not has_macro_outputs:
            manual_outputs = find_balanced_content(
                content,
                r"(?:outputs|let\s+mut\s+outputs)\s*(?::\s*|\s*=\s*)(?:alloc::)?vec!\[",
            )
            if manual_outputs:
                outputs.extend(parse_manual_block(manual_outputs))

        # Extract Group Ports
        group_match = re.search(r'#\[group\s*\(.*?count\s*=\s*"([^"]+)"', content)
        if group_match:
            N = eval_count(group_match.group(1))
            group_ports_content = find_balanced_content(
                content, r"#\[group_ports\s*\(", "(", ")"
            )
            if group_ports_content and N > 0:
                gps = parse_macro_block(group_ports_content, is_group=True)
                for prefix in gps:
                    for i in range(N):
                        inputs.append(f"{prefix}{i}")

        if "universal_sequencer" in filepath:
            outputs.append("events")
            outputs.append("midi_synth_8")
            for i in range(8):
                outputs.append(f"midi_drums_{i}")
            for i in range(8):
                outputs.append(f"midi_synth_{i}")

        return {"inputs": inputs, "outputs": outputs}, None
    except (OSError, ValueError, re.error) as e:
        return None, str(e)


def extract_ports_from_doc(filepath):
    """
    Extracts Inputs and Outputs sections from Markdown.
    Returns {'inputs': [names], 'outputs': [names]}
    """
    try:
        with open(filepath, "r", encoding="utf-8") as f:
            lines = f.readlines()

        inputs = []
        outputs = []

        current_section = None

        # Simple state machine
        for line in lines:
            line = line.strip()
            if line.startswith("## Inputs"):
                current_section = "inputs"
            elif line.startswith("## Outputs"):
                current_section = "outputs"
            elif line.startswith("## "):
                current_section = None

            if current_section and line.startswith("- **"):
                # Match: - **Name**: Description
                match = re.match(r"-\s*\*\*([^*]+)\*\*:", line)
                if match:
                    name = match.group(1).strip("`")
                    if current_section == "inputs":
                        inputs.append(name)
                    elif current_section == "outputs":
                        outputs.append(name)

        return {"inputs": inputs, "outputs": outputs}, None
    except (OSError, ValueError, re.error) as e:
        return None, str(e)


def check_coverage():
    src_dir = os.path.abspath("crates/tonarack/src/modules")
    tests_dir = os.path.abspath("crates/tonarack/tests/modules")
    docs_dir = os.path.abspath("docs/modules")

    print("Checking module coverage & ports...\n")

    # 1. Find all defined modules in src/modules
    defined_modules = {}  # name -> filename (without extension)
    src_files = []  # just filenames without extension

    def scan_file_for_module(filepath):
        try:
            with open(filepath, "r", encoding="utf-8") as f:
                content = f.read()
                match = re.search(r"impl\s+TonaRackModule\s+for\s+(\w+)", content)
                if match:
                    return match.group(1)
        except OSError as err:
            print(f"Warning: failed to read {filepath}: {err}", file=sys.stderr)
        return None

    # Scan Source
    if not os.path.exists(src_dir):
        print(f"{RED}Error: Source directory {src_dir} not found.{RESET}")
        sys.exit(1)

    for entry in os.scandir(src_dir):
        if entry.name in ["mod.rs", "lib.rs"]:
            continue

        filepath = None
        mod_name_key = None

        if entry.is_file() and entry.name.endswith(".rs"):
            filepath = entry.path
            mod_name_key = entry.name[:-3]
        elif entry.is_dir():
            mod_rs = os.path.join(entry.path, "mod.rs")
            if os.path.exists(mod_rs):
                filepath = mod_rs
                mod_name_key = entry.name

        if filepath:
            src_files.append(mod_name_key)
            mod_struct_name = scan_file_for_module(filepath)
            if mod_struct_name:
                defined_modules[mod_name_key] = {
                    "struct": mod_struct_name,
                    "path": filepath,
                }

    # 2. (Registration Check Removed)
    # Registration is now automatically handled at compile-time by `crates/tonarack/build.rs`,
    # so we no longer need to manually verify if modules are registered in `lib.rs`.

    has_error = False

    # Check Tests
    test_files = set()
    if os.path.exists(tests_dir):
        for entry in os.scandir(tests_dir):
            if (
                entry.is_file()
                and entry.name.endswith(".rs")
                and entry.name != "mod.rs"
            ):
                test_files.add(entry.name[:-3])

    missing_tests = [m for m in src_files if m not in test_files]
    if missing_tests:
        print(f"{RED}❌ DETECTED MISSING TESTS:{RESET}")
        for m in sorted(missing_tests):
            print(f"  - tests/modules/{m}.rs")
        print(f"{YELLOW}Fix: Create test files.{RESET}\n")
        has_error = True
    else:
        print(f"{GREEN}✅ All modules have tests.{RESET}")

    # Check Documentation & Ports
    missing_docs = []
    port_mismatches = []

    for key in src_files:
        info = defined_modules.get(key)
        if not info:
            # Might happen if we found a file but no TonaRackModule impl?
            # Or if it's a helper file? We skip port checks for helpers.
            continue

        rust_path = info["path"]
        doc_path = os.path.join(docs_dir, f"{key}.md")

        if not os.path.exists(doc_path):
            missing_docs.append(key)
            continue

        # Extract Ports
        rust_ports, r_err = extract_ports_from_rust(rust_path)
        doc_ports, d_err = extract_ports_from_doc(doc_path)

        if r_err:
            print(f"{RED}Error parsing {key}.rs: {r_err}{RESET}")
            has_error = True
            continue
        if d_err:
            print(f"{RED}Error parsing {key}.md: {d_err}{RESET}")
            has_error = True
            continue

        # Compare
        mismatch = []
        # Missing Inputs in Doc
        for inp in rust_ports["inputs"]:
            if inp not in doc_ports["inputs"]:
                mismatch.append(f"Missing Input doc: '{inp}'")
        # Extra Inputs in Doc
        for inp in doc_ports["inputs"]:
            if inp not in rust_ports["inputs"]:
                mismatch.append(f"Extra Input doc: '{inp}'")

        # Missing Outputs in Doc
        for out in rust_ports["outputs"]:
            if out not in doc_ports["outputs"]:
                mismatch.append(f"Missing Output doc: '{out}'")
        # Extra Outputs in Doc
        for out in doc_ports["outputs"]:
            if out not in rust_ports["outputs"]:
                mismatch.append(f"Extra Output doc: '{out}'")

        if mismatch:
            port_mismatches.append((key, mismatch))

    if missing_docs:
        print(f"{RED}❌ DETECTED MISSING DOCUMENTATION:{RESET}")
        for m in sorted(missing_docs):
            print(f"  - docs/modules/{m}.md")
        has_error = True
    else:
        print(f"{GREEN}✅ All modules have documentation.{RESET}")

    if port_mismatches:
        print(f"{RED}❌ DETECTED PORT DOCUMENTATION MISMATCHES:{RESET}")
        for key, errors in port_mismatches:
            print(f"  In {key}:")
            for e in errors:
                print(f"    - {e}")
        print(f"{YELLOW}Fix: Run python3 scripts/sync_ports.py{RESET}\n")
        has_error = True
    else:
        print(f"{GREEN}✅ All port definitions match documentation.{RESET}")

    # Check doc content completeness across all docs/modules/*.md
    stub_docs = []
    for entry in os.scandir(docs_dir):
        if entry.is_file() and entry.name.endswith(".md") and entry.name != "README.md":
            with open(entry.path, "r", encoding="utf-8") as df:
                text = df.read()
            non_empty = [l for l in text.splitlines() if l.strip()]
            if len(non_empty) < 5:
                stub_docs.append(f"{entry.name}: too short ({len(non_empty)} lines)")
            if (
                "future work, currently raw waveforms" in text.lower()
                or "fundsp" in text.lower()
            ):
                stub_docs.append(
                    f"{entry.name}: contains stale placeholder/prototype text"
                )

    if stub_docs:
        print(f"{RED}❌ DETECTED INCOMPLETE/STALE DOCUMENTATION FILES:{RESET}")
        for s in sorted(stub_docs):
            print(f"  - docs/modules/{s}")
        has_error = True
    else:
        print(
            f"{GREEN}✅ All documentation files have complete, up-to-date content.{RESET}"
        )

    if has_error:
        sys.exit(1)
    else:
        print(f"\n{GREEN}All checks passed! 🚀{RESET}")
        sys.exit(0)


if __name__ == "__main__":
    check_coverage()
