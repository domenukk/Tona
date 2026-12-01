#!/usr/bin/env python3
import os
from pathlib import Path
import re
import shutil
import sys

REPO_ROOT = Path(__file__).resolve().parent.parent
os.chdir(REPO_ROOT)

# ANSI Colors
RED = "\033[91m"
GREEN = "\033[92m"
YELLOW = "\033[93m"
RESET = "\033[0m"


def extract_ports_from_rust(filepath, key=None):
    """
    Extracts Input and Output ports from a Rust file with descriptions.
    Returns {'inputs': [(name, desc)], 'outputs': [(name, desc)]}
    """
    if "clap_host" in filepath:
        return {"inputs": [("midi", "MIDI events input.")], "outputs": []}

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
                port_doc = resolve_str_expr(m.group(3))
                if port_name is not None and port_doc is not None:
                    found_ports.append((port_name, port_doc))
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
                if sub_content:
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
                    doc_match = re.search(r'doc\s*=\s*"([^"]+)"', sub_content)
                    if doc_match:
                        desc = doc_match.group(1)
                        if is_group:
                            prefix_match = re.search(
                                r'prefix\s*=\s*"([^"]+)"', sub_content
                            )
                            if prefix_match:
                                found_ports.append((prefix_match.group(1), desc))
                        else:
                            count_match = re.search(
                                r'count\s*=\s*"([^"]+)"', sub_content
                            )
                            if count_match:
                                N = eval_count(count_match.group(1))
                                for i in range(N):
                                    found_ports.append(
                                        (f"{port_name}{i}", f"{desc} {i}")
                                    )
                            else:
                                found_ports.append((port_name, desc))
            return found_ports

        def find_all_balanced_content(
            full_text, start_regex, open_char="[", close_char="]"
        ):
            results = []
            pos = 0
            while True:
                match = re.search(start_regex, full_text[pos:], re.DOTALL)
                if not match:
                    break
                start_idx = pos + match.end()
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
                    results.append(full_text[start_idx : idx - 1])
                    pos = idx
                else:
                    break
            return results

        # Extract Inputs
        macro_inputs_list = find_all_balanced_content(
            content, r"#\[inputs\s*\(", "(", ")"
        )
        if macro_inputs_list:
            for mi in macro_inputs_list[:1]:
                inputs.extend(parse_macro_block(mi))
        else:
            manual_inputs = find_balanced_content(
                content,
                r"(?:inputs|let\s+mut\s+inputs)\s*(?::\s*|\s*=\s*)(?:alloc::)?vec!\[",
            )
            if manual_inputs:
                inputs.extend(parse_manual_block(manual_inputs))

        # Extract Outputs
        macro_outputs_list = find_all_balanced_content(
            content, r"#\[outputs\s*\(", "(", ")"
        )
        if macro_outputs_list:
            for mo in macro_outputs_list[:1]:
                outputs.extend(parse_macro_block(mo))
        else:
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
                for prefix, desc in gps:
                    for i in range(N):
                        inputs.append((f"{prefix}{i}", f"{desc} {i}."))

        if "universal_sequencer" in filepath:
            outputs.append(("events", "Alias for midi_out_0 (Legacy)"))
            outputs.append(("midi_synth_8", "Legacy expansion port"))
            for i in range(8):
                outputs.append((f"midi_drums_{i}", f"Legacy alias for midi_out_{i}"))
            for i in range(8):
                outputs.append((f"midi_synth_{i}", f"Legacy alias for midi_out_{i+8}"))

        return {"inputs": inputs, "outputs": outputs}
    except (OSError, ValueError, re.error) as e:
        raise RuntimeError(f"Error parsing Rust {filepath}: {e}") from e


def update_doc_file(doc_path, ports):
    """
    Updates the doc file with new port info.
    """
    if not os.path.exists(doc_path):
        print(f"{YELLOW}Warning: {doc_path} does not exist. Skipping.{RESET}")
        return False

    with open(doc_path, "r", encoding="utf-8") as f:
        lines = f.readlines()

    new_lines = []

    # We want to replace "## Inputs" and "## Outputs" sections.
    # State machine:
    # COPY: Copy lines until we hit "## Inputs" or "## Outputs"
    # SKIP: Skip lines until we hit "## " (next section) or EOF

    state = "COPY"
    seen_inputs = False
    seen_outputs = False

    # First, let's inject our ports into memory strings
    input_section = ["## Inputs\n"]
    if not ports["inputs"]:
        input_section.append("- None\n")
    else:
        for name, desc in ports["inputs"]:
            input_section.append(f"- **`{name}`**: {desc}\n")
    input_section.append("\n")  # Spacer

    output_section = ["## Outputs\n"]
    if not ports["outputs"]:
        output_section.append("- None\n")
    else:
        for name, desc in ports["outputs"]:
            output_section.append(f"- **`{name}`**: {desc}\n")
    output_section.append("\n")  # Spacer

    # Helper to check if line is a header
    def is_header(l):
        return l.startswith("## ")

    iterator = iter(lines)

    try:
        while True:
            line = next(iterator)

            if line.startswith("## Inputs"):
                if not seen_inputs:
                    new_lines.extend(input_section)
                    seen_inputs = True
                state = "SKIP_INPUTS"
                continue

            if line.startswith("## Outputs"):
                if not seen_outputs:
                    new_lines.extend(output_section)
                    seen_outputs = True
                state = "SKIP_OUTPUTS"
                continue

            if state == "SKIP_INPUTS":
                if is_header(line):
                    state = "COPY"
                    # Fallthrough to process this header
                else:
                    continue  # Skip old input lines

            if state == "SKIP_OUTPUTS":
                if is_header(line):
                    state = "COPY"
                else:
                    continue

            # If we are here, we are in COPY state or just switched back
            # However, if we just switched back, we need to process the current 'line' (the header)

            if line.startswith("## Inputs"):
                if not seen_inputs:
                    new_lines.extend(input_section)
                    seen_inputs = True
                state = "SKIP_INPUTS"
                continue
            if line.startswith("## Outputs"):
                if not seen_outputs:
                    new_lines.extend(output_section)
                    seen_outputs = True
                state = "SKIP_OUTPUTS"
                continue

            new_lines.append(line)

    except StopIteration:
        pass

    # If the file didn't have Inputs or Outputs sections, we should append them?
    # Usually we expect them to be there. If not, maybe we shouldn't touch it or append to end?
    # For now, let's assume if we didn't see them, we append them before "## Parameters" if exists, or at end.

    # Check if we added them
    has_inputs = any(l.startswith("## Inputs") for l in new_lines)
    has_outputs = any(l.startswith("## Outputs") for l in new_lines)

    if not has_inputs or not has_outputs:
        # Append missing sections
        # This is a bit rough, but better than losing info.
        if not has_inputs:
            new_lines.extend(input_section)
        if not has_outputs:
            new_lines.extend(output_section)

    with open(doc_path, "w", encoding="utf-8") as f:
        f.writelines(new_lines)

    return True


def sync_ports():
    src_dir = os.path.abspath("crates/tonarack/src/modules")
    docs_dir = os.path.abspath("docs/modules")

    print(f"Syncing ports from {src_dir} to {docs_dir}...\n")

    for entry in os.scandir(src_dir):
        if entry.name in ["mod.rs", "lib.rs"]:
            continue

        key = None
        path = None

        if entry.is_file() and entry.name.endswith(".rs"):
            key = entry.name[:-3]
            path = entry.path
        elif entry.is_dir():
            mod_rs = os.path.join(entry.path, "mod.rs")
            if os.path.exists(mod_rs):
                key = entry.name
                path = mod_rs

        if key and path:
            print(f"Processing {key}...")
            # Extract
            ports = extract_ports_from_rust(path, key=key)
            # Update Doc
            doc_path = os.path.join(docs_dir, f"{key}.md")
            if update_doc_file(doc_path, ports):
                packaged_copy = os.path.join("crates/tonband/docs/modules", f"{key}.md")
                if os.path.exists(packaged_copy):
                    shutil.copy2(doc_path, packaged_copy)
                print(f"  {GREEN}Updated {key}.md{RESET}")
            else:
                print(f"  {YELLOW}Skipped {key}{RESET}")

    print(f"\n{GREEN}Sync Complete! Run scripts/check_modules.py to verify.{RESET}")


if __name__ == "__main__":
    sync_ports()
