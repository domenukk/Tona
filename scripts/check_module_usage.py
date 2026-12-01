import os
import re
import json
import glob

MODULES_DIR = "crates/tonband/src/modules"
PRESETS_DIR = "assets/presets"


def get_module_node_types():
    module_types = {}
    pattern = re.compile(r'impl_node_state!\(\s*\w+\s*,\s*"([^"]+)"')

    for filename in os.listdir(MODULES_DIR):
        if not filename.endswith(".rs"):
            continue

        filepath = os.path.join(MODULES_DIR, filename)
        try:
            with open(filepath, "r") as f:
                content = f.read()
                match = pattern.search(content)
                if match:
                    node_type = match.group(1)
                    module_types[node_type] = filename
                else:
                    # Check for manual implementation or other patterns if needed
                    # specific hardcoded checks for known modules that might not use the macro
                    if (
                        filename == "midi_utilities.rs" and "MidiConverter" in content
                    ):  # Example
                        pass
        except Exception as e:
            print(f"Error reading {filename}: {e}")

    return module_types


def get_used_node_types():
    used_types = set()
    preset_files = glob.glob(os.path.join(PRESETS_DIR, "*.json"))

    for filepath in preset_files:
        try:
            with open(filepath, "r") as f:
                data = json.load(f)
                nodes = data.get("nodes", {})
                for node in nodes.values():
                    state = node.get("state", {})
                    node_type = state.get("type")
                    if node_type:
                        used_types.add(node_type)
        except Exception as e:
            print(f"Error reading preset {filepath}: {e}")

    return used_types


def main():
    available_modules = get_module_node_types()
    used_modules = get_used_node_types()

    print("Available Modules (from source):")
    for name, filename in available_modules.items():
        print(f"  {name} ({filename})")

    print("\nUsed Modules (in presets):")
    for name in sorted(used_modules):
        print(f"  {name}")

    unused = set(available_modules.keys()) - used_modules

    print("\nUnused Modules:")
    if unused:
        for name in unused:
            print(f"  {name} ({available_modules[name]})")
    else:
        print("  None! All modules are used.")


if __name__ == "__main__":
    main()
