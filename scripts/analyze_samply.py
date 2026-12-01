import json
import sys
import subprocess


def analyze_thread(thread, global_strings, libs):
    print(f"\nAnalyzing thread: {thread.get('name', 'Unknown')}")

    # Tables for resolution
    rt = thread.get("resourceTable", {})

    # Resolve string table locally
    st_strings = []
    if "string" in rt:
        st_strings = rt.get("string", [])
    elif "strings" in rt:
        st_strings = rt.get("strings", [])

    if not st_strings:
        st = thread.get("stringTable", {})
        if isinstance(st, dict):
            st_strings = st.get("string", []) or st.get("strings", [])
        elif isinstance(st, list):
            st_strings = st

    if not st_strings:
        st_strings = thread.get("stringArray", [])

    if not st_strings and global_strings:
        st_strings = global_strings

    # Aggregation by Library
    lib_counts = {}

    # Check if we have resourceTable and it has 'lib'
    rt_lib = rt.get("lib", [])
    func_table = thread.get("funcTable", {})
    ft_resource = func_table.get("resource", [])
    ft_names = func_table.get("name", [])

    # Collect strings per library for symbolication
    # We need to map string_index -> lib_path

    # Pre-calculate lib paths
    lib_paths = []
    for l in libs:
        p = l.get("path", "")
        lib_paths.append(p)

    strings_to_resolve = {}  # lib_path -> set(string_index)

    # Iterate funcTable to associate strings with libs
    for i, str_idx in enumerate(ft_names):
        if str_idx >= len(st_strings):
            continue
        s = st_strings[str_idx]
        if not isinstance(s, str) or not s.startswith("0x"):
            continue

        # Find lib for this func
        lib_path = None
        if i < len(ft_resource):
            res_idx = ft_resource[i]
            if res_idx != -1 and res_idx < len(rt_lib):
                lib_idx = rt_lib[res_idx]
                if lib_idx < len(lib_paths):
                    lib_path = lib_paths[lib_idx]

        if lib_path:
            if lib_path not in strings_to_resolve:
                strings_to_resolve[lib_path] = set()
            strings_to_resolve[lib_path].add(str_idx)

    # Now resolve
    resolved_total = 0

    for lib_path, str_indices in strings_to_resolve.items():
        if not lib_path:
            continue

        # Filter indices that are actually hex strings (double check)
        hex_indices = [si for si in str_indices if st_strings[si].startswith("0x")]
        if not hex_indices:
            continue

        print(f"Resolving {len(hex_indices)} symbols for {lib_path.split('/')[-1]}...")

        # Prepare addresses
        addrs = [st_strings[si] for si in hex_indices]

        # Run atos
        # Batching
        BATCH = 1000
        resolved_map = {}  # addr -> symbol

        for i in range(0, len(addrs), BATCH):
            chunk = addrs[i : i + BATCH]
            # Try -l 0 for everything first
            cmd = ["atos", "-o", lib_path, "-l", "0"] + chunk
            try:
                res = subprocess.run(cmd, capture_output=True, text=True)
                if res.returncode == 0:
                    lines = res.stdout.strip().split("\n")
                    if len(lines) == len(chunk):
                        for j, sym in enumerate(lines):
                            original = chunk[j]
                            if sym.strip() != original and not sym.strip().startswith(
                                "0x"
                            ):
                                resolved_map[original] = sym.strip()
            except (OSError, subprocess.SubprocessError) as e:
                print(f"atos error for {lib_path}: {e}")

        # If yield low, try autoslide for main binary?
        if (
            not resolved_map and "profile_runner" not in lib_path
        ):  # Try offset for ANY lib if failed, but mainly main binary
            # Try adding 0x100000000 to addresses for macOS main binary often
            print(f"Retrying {lib_path.split('/')[-1]} with 0x100000000 offset...")
            offset = 0x100000000

            chunk_int = []
            for a in addrs:
                try:
                    chunk_int.append(hex(int(a, 16) + offset))
                except ValueError:
                    chunk_int.append(a)

            for i in range(0, len(chunk_int), BATCH):
                chunk = chunk_int[i : i + BATCH]
                original_chunk = addrs[i : i + BATCH]
                cmd = ["atos", "-o", lib_path] + chunk
                try:
                    res = subprocess.run(
                        cmd, capture_output=True, text=True, check=False
                    )
                    if res.returncode == 0:
                        lines = res.stdout.strip().split("\n")
                        if len(lines) == len(original_chunk):
                            for j, sym in enumerate(lines):
                                original = original_chunk[j]
                                if sym.strip() != chunk[
                                    j
                                ] and not sym.strip().startswith("0x"):
                                    resolved_map[original] = sym.strip()
                except (OSError, subprocess.SubprocessError) as err:
                    print(f"atos offset retry error for {lib_path}: {err}")

        # Update strings
        for si in hex_indices:
            addr = st_strings[si]
            if addr in resolved_map:
                st_strings[si] = resolved_map[addr]
                resolved_total += 1

    print(f"Total Symbolicated: {resolved_total}")

    samples = thread.get("samples", {})
    s_stacks = samples.get("stack", [])
    stack_table = thread.get("stackTable", {})
    st_frames = stack_table.get("frame", [])

    frame_table = thread.get("frameTable", {})
    fr_funcs = frame_table.get("func", [])

    if not s_stacks or not st_frames:
        print("Missing stack or frame data for aggregation.")
        return

    # Count leaf libraries
    unknown_lib_count = 0

    for stack_idx in s_stacks:
        if stack_idx is None:
            continue
        if stack_idx < len(st_frames):
            frame_idx = st_frames[stack_idx]
            if frame_idx < len(fr_funcs):
                func_idx = fr_funcs[frame_idx]

                # Resolve func -> lib
                lib_idx = -1
                if func_idx < len(ft_resource):
                    res_idx = ft_resource[func_idx]
                    if res_idx != -1 and res_idx < len(rt_lib):
                        lib_idx = rt_lib[res_idx]

                if lib_idx != -1 and lib_idx < len(libs):
                    lib_name = libs[lib_idx].get("name", "Unknown Lib")
                    lib_counts[lib_name] = lib_counts.get(lib_name, 0) + 1
                else:
                    unknown_lib_count += 1
            else:
                unknown_lib_count += 1
        else:
            unknown_lib_count += 1

    # Sort and print Top Libs
    print(f"\nTop Libraries by Self Samples (Total: {len(s_stacks)}):")
    sorted_libs = sorted(lib_counts.items(), key=lambda x: x[1], reverse=True)
    for name, count in sorted_libs[:20]:
        print(f"{count:5d} : {name}")
    print(f"{unknown_lib_count:5d} : Unknown/None")

    # Top Functions with Lib
    print(f"\nTop Functions by Self Samples:")
    func_counts = {}
    for stack_idx in s_stacks:
        if stack_idx is None:
            continue
        if stack_idx < len(st_frames):
            frame_idx = st_frames[stack_idx]
            if frame_idx < len(fr_funcs):
                func_idx = fr_funcs[frame_idx]
                func_counts[func_idx] = func_counts.get(func_idx, 0) + 1

    sorted_funcs = sorted(func_counts.items(), key=lambda x: x[1], reverse=True)
    for func_idx, count in sorted_funcs[:20]:
        # Get func name/address and lib
        name = "Unknown"
        if func_idx < len(ft_names):
            # ft_names[func_idx] is index into stringTable
            st_idx = ft_names[func_idx]
            if st_idx < len(st_strings):
                name = st_strings[st_idx]
            else:
                name = f"StringIdx({st_idx})"

        # Get Lib
        lib_name = "Unknown Lib"
        if func_idx < len(ft_resource):
            res_idx = ft_resource[func_idx]
            if res_idx != -1 and res_idx < len(rt_lib):
                lib_idx = rt_lib[res_idx]
                if lib_idx < len(libs):
                    lib_name = libs[lib_idx].get("name", "Unknown")

        print(f"{count:5d} : {name} ({lib_name})")

        # Print one representative stack trace for this function
        # Find a sample that uses this func
        example_stack_idx = None
        for s_idx in s_stacks:
            if s_idx is not None and s_idx < len(st_frames):
                fr_idx = st_frames[s_idx]
                if fr_idx < len(fr_funcs) and fr_funcs[fr_idx] == func_idx:
                    example_stack_idx = s_idx
                    break

        if example_stack_idx is not None:
            print("    Stack:")
            curr = example_stack_idx
            depth = 0
            while curr is not None and depth < 10:
                # Resolve frame
                if curr >= len(st_frames):
                    break
                f_idx = st_frames[curr]
                if f_idx >= len(fr_funcs):
                    break
                fn_idx = fr_funcs[f_idx]

                # Resolve name
                fn_name = "Unknown"
                if fn_idx < len(ft_names):
                    sx = ft_names[fn_idx]
                    if sx < len(st_strings):
                        fn_name = st_strings[sx]

                print(f"     <- {fn_name}")

                # Move up
                if curr < len(stack_table.get("prefix", [])):
                    curr = stack_table["prefix"][curr]
                else:
                    curr = None
                depth += 1


def analyze(path):
    print(f"Loading {path}...")
    with open(path, "r", encoding="utf-8") as f:
        data = json.load(f)

    libs = data.get("libs", [])

    # Extract global strings
    shared_string_table = []
    if "threads" in data:
        for t in data["threads"]:
            st = t.get("stringTable", {})
            strs = []
            if isinstance(st, dict):
                strs = st.get("string", []) or st.get("strings", [])
            elif isinstance(st, list):
                strs = st

            if strs:
                shared_string_table = strs
                break

    # Print all libs found
    print(f"Found {len(libs)} libraries in profile:")
    for l in libs:
        print(f" - {l.get('name', 'Unknown')} ({l.get('path', 'No Path')})")

    for i, t in enumerate(data.get("threads", [])):
        length = t.get("samples", {}).get("length", 0)
        print(f"Thread {i}: {t.get('name', 'Unknown')} ({length} samples)")
        if length > 10:
            analyze_thread(t, shared_string_table, libs)


if __name__ == "__main__":
    if len(sys.argv) > 1:
        analyze(sys.argv[1])
    else:
        analyze("profile.json")
