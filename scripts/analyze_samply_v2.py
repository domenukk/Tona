import json
import subprocess
import sys
import os
import shutil


def check_call(cmd):
    try:
        return subprocess.check_output(
            cmd, stderr=subprocess.DEVNULL, text=True
        ).strip()
    except (OSError, subprocess.SubprocessError):
        return None


class Symbolizer:
    def __init__(self, libs):
        self.libs = libs
        self.cache = {}  # (lib_path, addr) -> symbol
        self.is_mac = sys.platform == "darwin"
        self.has_addr2line = shutil.which("addr2line") is not None

    def resolve(self, lib_path, addrs):
        if not lib_path:
            return

        # Filter out already cached
        to_resolve = [a for a in addrs if (lib_path, a) not in self.cache]
        if not to_resolve:
            return

        resolved_here = {}

        if self.is_mac:
            # Strategy 1: Direct
            self._batch_resolve_atos(lib_path, to_resolve, "0", resolved_here)

            # Check success rate. If low, and it's likely our binary, try offset
            misses = [a for a in to_resolve if a not in resolved_here]
            if misses and ("tona" in lib_path or "profile_runner" in lib_path):
                # Try offset 0x100000000 by adding it to addresses
                offset = 0x100000000
                adjusted_map = {hex(int(a, 16) + offset): a for a in misses}
                adjusted_list = list(adjusted_map.keys())

                temp_results = {}
                # Helper will use these new addresses
                self._batch_resolve_atos(lib_path, adjusted_list, "0", temp_results)

                # Map back to original
                for adj, sym in temp_results.items():
                    orig = adjusted_map.get(adj)
                    if orig:
                        resolved_here[orig] = sym
        elif self.has_addr2line:
            self._batch_resolve_addr2line(lib_path, to_resolve, resolved_here)

        # Update cache
        for a, sym in resolved_here.items():
            self.cache[(lib_path, a)] = sym

    def _batch_resolve_atos(self, lib_path, addrs, load_addr, result_map):
        BATCH = 1000
        for i in range(0, len(addrs), BATCH):
            chunk = addrs[i : i + BATCH]
            cmd = ["atos", "-o", lib_path, "-l", load_addr] + chunk
            try:
                res = subprocess.run(cmd, capture_output=True, text=True)
                if res.returncode == 0:
                    lines = res.stdout.strip().split("\n")
                    if len(lines) == len(chunk):
                        for j, sym in enumerate(lines):
                            if not sym.startswith("0x") and sym != chunk[j]:
                                result_map[chunk[j]] = sym
            except (OSError, subprocess.SubprocessError) as err:
                print(f"atos batch error for {lib_path}: {err}", file=sys.stderr)

    def _batch_resolve_addr2line(self, lib_path, addrs, result_map):
        # addr2line -e <lib> -f -C <hex_addr> ...
        # It reads from stdin usually or args
        BATCH = 1000
        for i in range(0, len(addrs), BATCH):
            chunk = addrs[i : i + BATCH]
            cmd = ["addr2line", "-e", lib_path, "-f", "-C"] + chunk
            try:
                res = subprocess.run(cmd, capture_output=True, text=True)
                if res.returncode == 0:
                    lines = res.stdout.strip().split("\n")
                    # Output is 2 lines per address: Function Name \n File:Line
                    if len(lines) >= len(chunk) * 2:
                        for j, addr in enumerate(chunk):
                            func = lines[j * 2].strip()
                            fileline = lines[j * 2 + 1].strip()
                            if func != "??" and func:
                                result_map[addr] = f"{func} at {fileline}"
            except (OSError, subprocess.SubprocessError) as err:
                print(f"addr2line batch error for {lib_path}: {err}", file=sys.stderr)

    def get(self, lib_path, addr):
        return self.cache.get((lib_path, addr), addr)


def analyze(path):
    print(f"Loading {path}...")
    with open(path, "r") as f:
        data = json.load(f)

    libs = data.get("libs", [])
    symbolizer = Symbolizer(libs)

    # Global strings strings
    global_strings = []
    if "threads" in data:
        for t in data["threads"]:
            st = t.get("stringTable", {})
            if isinstance(st, list):
                global_strings = st
            elif isinstance(st, dict):
                global_strings = st.get("string", []) or st.get("strings", [])
            if global_strings:
                break

    # 1. Identify Threads
    threads = data.get("threads", [])
    print(f"Found {len(threads)} threads.")

    for t_idx, thread in enumerate(threads):
        name = thread.get("name", f"Thread {t_idx}")
        samples = thread.get("samples", {})
        length = samples.get("length", 0)

        if length < 100:
            continue
        print(f"\n{'='*80}")
        print(f"THREAD: {name} (Samples: {length})")
        print(f"{'='*80}")

        # Parse tables
        stack_table = thread.get("stackTable", {})
        frame_table = thread.get("frameTable", {})
        func_table = thread.get("funcTable", {})
        resource_table = thread.get("resourceTable", {})

        st_frames = stack_table.get("frame", [])
        st_prefix = stack_table.get("prefix", [])
        fr_funcs = frame_table.get("func", [])

        # String table for this thread
        st = thread.get("stringTable", {})
        strings = []
        if isinstance(st, list):
            strings = st
        elif isinstance(st, dict):
            strings = st.get("string", []) or st.get("strings", [])
        if not strings:
            strings = thread.get("stringArray", [])
        if not strings:
            strings = global_strings

        # Lib lookup
        rt_lib = resource_table.get("lib", [])
        ft_resource = func_table.get("resource", [])
        ft_name = func_table.get("name", [])

        # Helper to get frame info
        frame_cache = {}

        def resolve_frame_info_batch(frame_indices):
            needed = [fi for fi in frame_indices if fi not in frame_cache]
            if not needed:
                return

            by_lib = {}

            for fi in needed:
                if fi >= len(fr_funcs):
                    frame_cache[fi] = ("UnknownFrame", None, "Unknown")
                    continue

                func_idx = fr_funcs[fi]
                fname = "UnknownFunc"
                if func_idx < len(ft_name):
                    s_idx = ft_name[func_idx]
                    if s_idx < len(strings):
                        fname = strings[s_idx]

                lpath = None
                lname = "UnknownLib"
                if func_idx < len(ft_resource):
                    ridx = ft_resource[func_idx]
                    if ridx != -1 and ridx < len(rt_lib):
                        lidx = rt_lib[ridx]
                        if lidx < len(libs):
                            lpath = libs[lidx].get("path")
                            lname = libs[lidx].get("name")

                if lpath and fname.startswith("0x"):
                    if lpath not in by_lib:
                        by_lib[lpath] = []
                    by_lib[lpath].append((fi, fname))

                frame_cache[fi] = (fname, lpath, lname)

            for lpath, items in by_lib.items():
                addrs = [x[1] for x in items]
                symbolizer.resolve(lpath, addrs)
                for fi, addr_str in items:
                    sym = symbolizer.get(lpath, addr_str)
                    old = frame_cache[fi]
                    frame_cache[fi] = (sym, old[1], old[2])

        # 2. Aggregation: Inclusive & Self Time
        inclusive_counts = {}  # frame_idx -> count
        self_counts = {}  # frame_idx -> count

        s_stacks = samples.get("stack", [])

        for s in s_stacks:
            if s is None:
                continue

            # Current stack trace frames
            curr = s
            seen_in_stack = set()
            depth = 0

            # Self time (leaf)
            if curr < len(st_frames):
                fi = st_frames[curr]
                self_counts[fi] = self_counts.get(fi, 0) + 1

            while curr is not None and depth < 200:
                if curr >= len(st_frames):
                    break
                fi = st_frames[curr]

                if fi not in seen_in_stack:
                    inclusive_counts[fi] = inclusive_counts.get(fi, 0) + 1
                    seen_in_stack.add(fi)  # Count once per sample

                if curr < len(st_prefix):
                    curr = st_prefix[curr]
                else:
                    curr = None
                depth += 1

        # -- REPORTING --

        # -- HEURISTICS --
        def is_interesting(fn, ln):
            if not fn or not ln:
                return False
            # Adjust this to match your crate name or key dependencies
            return "tona" in ln or fn.startswith("tona")

        # -- REPORTING --

        # A. TOP INCLUSIVE TIME (Filtered)
        print("\n[TOP INCLUSIVE TIME (Tona Code)]")
        sorted_inc = sorted(inclusive_counts.items(), key=lambda x: x[1], reverse=True)

        # Batch resolve top inclusive (resolve more to find interesting ones)
        to_resolve_inc = [x[0] for x in sorted_inc[:1000]]
        resolve_frame_info_batch(to_resolve_inc)

        shown = 0
        for fi, count in sorted_inc:
            if shown >= 20:
                break
            if fi not in frame_cache:
                resolve_frame_info_batch([fi])

            if fi in frame_cache:
                fn, lp, ln = frame_cache[fi]
                if is_interesting(fn, ln):
                    print(f"{count:5d} ({count/length*100:.1f}%) : {fn} [{ln}]")
                    shown += 1

        # B. TOP SELF TIME
        print("\n[TOP SELF TIME (Hotspots)]")
        # For self time, we show the leaf (whatever it is) but compress the stack to show our code
        sorted_self = sorted(self_counts.items(), key=lambda x: x[1], reverse=True)

        to_resolve_self = [x[0] for x in sorted_self[:50]]
        resolve_frame_info_batch(to_resolve_self)

        for fi, count in sorted_self[:20]:
            fn, lp, ln = frame_cache[fi]
            # If it's a system function with very few samples, skip?
            # But if it's a hotspot, show it.

            print(f"{count:5d} ({count/length*100:.1f}%) : {fn} [{ln}]")

            # Find relevant stacks (compressed)
            # We want to aggregate by the *compressed* path.
            # Compressed Path = Leaf -> First Interesting Caller -> Second Interesting Caller

            # Find relevant stacks (compressed)
            # We want to aggregate by the *compressed* path.
            # Compressed Path = Leaf -> First Interesting Caller -> Second Interesting Caller

            compressed_stacks = {}  # tuple(names) -> count

            # Optimization:
            # 1. Identify all frame indices involved in stacks for this leaf
            # 2. Resolve them all in batch
            # 3. Then walk and compress

            frames_to_resolve = set()
            for s_idx in s_stacks:
                curr = s_idx
                # Check if leaf matches (this is fast)
                if curr is not None and curr < len(st_frames) and st_frames[curr] == fi:
                    # Collect up to 50 frames up
                    d = 0
                    ptr = curr
                    if ptr < len(st_prefix):
                        ptr = st_prefix[ptr]
                    else:
                        ptr = None

                    while ptr is not None and d < 50:
                        frames_to_resolve.add(st_frames[ptr])
                        if ptr < len(st_prefix):
                            ptr = st_prefix[ptr]
                        else:
                            ptr = None
                        d += 1

            # Resolve all collected frames now
            resolve_frame_info_batch(list(frames_to_resolve))

            # Now build compressed stacks
            for s_idx in s_stacks:
                curr = s_idx
                if curr is not None and curr < len(st_frames) and st_frames[curr] == fi:
                    # Walk up
                    path = []
                    d = 0

                    # Walk callers
                    caller_ptr = curr
                    if caller_ptr < len(st_prefix):
                        caller_ptr = st_prefix[caller_ptr]
                    else:
                        caller_ptr = None

                    while caller_ptr is not None and d < 50:
                        cfi = st_frames[caller_ptr]
                        # Should be resolved now
                        if cfi in frame_cache:
                            cfn, clp, cln = frame_cache[cfi]
                            if is_interesting(cfn, cln):
                                path.append(f"{cfn} ({cln})")
                                if len(path) >= 2:
                                    break

                        if caller_ptr < len(st_prefix):
                            caller_ptr = st_prefix[caller_ptr]
                        else:
                            caller_ptr = None
                        d += 1

                    tup = tuple(path) if path else ("(No User Code Found)",)
                    compressed_stacks[tup] = compressed_stacks.get(tup, 0) + 1

            # Print top compressed stacks
            top_compressed = sorted(
                compressed_stacks.items(), key=lambda x: x[1], reverse=True
            )[:5]
            for path, cnt in top_compressed:
                print(f"      {cnt:4d}:", end="")
                stack_str = " <- ".join(path)
                print(f" <- {stack_str}")
            print("")


if __name__ == "__main__":
    if len(sys.argv) > 1:
        analyze(sys.argv[1])
    else:
        analyze("profile.json")
