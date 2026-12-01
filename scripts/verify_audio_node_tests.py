#!/usr/bin/env python3
import os
import re
import sys
import glob

workspace_dir = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
modules_dir = os.path.join(workspace_dir, "crates/tonband/src/modules")
tests_dir = os.path.join(workspace_dir, "crates/tonband/tests/modules")


def camel_to_snake(name):
    name = re.sub("(.)([A-Z][a-z]+)", r"\1_\2", name)
    return re.sub("([a-z0-9])([A-Z])", r"\1_\2", name).lower()


def _strip_cfg_test_tail(content: str) -> str:
    """Drop `#[cfg(test)]` module tails so test-only mock nodes aren't treated as production DSP nodes."""
    marker = re.search(r"(?m)^\s*#\[cfg\(test\)\]\s*\n\s*mod\s+", content)
    return content[: marker.start()] if marker else content


def get_nodes():
    nodes = []
    for root, dirs, files in os.walk(modules_dir):
        dirs[:] = [d for d in dirs if d != "tests"]
        for file in files:
            if (
                file.endswith(".rs")
                and file != "tests.rs"
                and not file.endswith("_tests.rs")
            ):
                path = os.path.join(root, file)
                with open(path, "r") as f:
                    content = _strip_cfg_test_tail(f.read())
                    # Find impl GraphNode for XYZNode
                    matches = re.findall(r"impl\s+GraphNode\s+for\s+(\w+)", content)
                    for match in matches:
                        nodes.append(
                            {
                                "name": match,
                                "file": os.path.relpath(path, modules_dir),
                                "snake_name": camel_to_snake(match.replace("Node", "")),
                            }
                        )
    return nodes


def verify_coverage():
    nodes = get_nodes()
    missing = []

    print(f"Verifying coverage for {len(nodes)} DSP nodes...")

    if not os.path.exists(tests_dir):
        print(f"Creating tests directory: {tests_dir}")
        os.makedirs(tests_dir, exist_ok=True)

    for node in nodes:
        snake = node["snake_name"]
        test_file_1 = os.path.join(tests_dir, f"{snake}.rs")
        test_file_2 = os.path.join(tests_dir, f"{snake}_test.rs")

        found = os.path.exists(test_file_1) or os.path.exists(test_file_2)

        if not found:
            # Fallback: check parent tests directory and globs
            parent_dir = os.path.dirname(tests_dir)
            p_test_1 = os.path.join(parent_dir, f"{snake}.rs")
            p_test_2 = os.path.join(parent_dir, f"{snake}_test.rs")

            found = os.path.exists(p_test_1) or os.path.exists(p_test_2)

            if not found:
                # Try glob search in both dirs
                matches = glob.glob(
                    os.path.join(tests_dir, f"{snake}*.rs")
                ) + glob.glob(os.path.join(parent_dir, f"{snake}*.rs"))
                found = len(matches) > 0

        if found:
            print(f"✅ {node['name']} -> tested")
        else:
            print(f"❌ {node['name']} -> Missing test file ({snake}.rs)")
            missing.append(node)

    print("\n--- Summary ---")
    print(f"Total Nodes: {len(nodes)}")
    print(f"Covered: {len(nodes) - len(missing)}")
    print(f"Missing: {len(missing)}")

    if missing:
        print("\nMissing Test Files:")
        for node in missing:
            print(
                f" - {node['name']} (Expected: {os.path.join('tests/modules', node['snake_name'] + '.rs')})"
            )
        return 1

    print("\nCoverage perfect! 🎉")
    return 0


if __name__ == "__main__":
    sys.exit(verify_coverage())
