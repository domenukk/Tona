import json
import sys
import argparse


def analyze_dhat(json_path):
    try:
        with open(json_path, "r") as f:
            data = json.load(f)
    except FileNotFoundError:
        print(f"Error: File not found: {json_path}")
        return
    except json.JSONDecodeError:
        print(f"Error: Invalid JSON in file: {json_path}")
        return

    # DHAT JSON structure usually has "pps" (program points)
    # Each PP has:
    # - "bk" (backtrace)
    # - "s" (total size)
    # - "b" (total blocks/count)
    # - "fs" (freed size: if fs == s, it's all freed)
    # - "mb" (max blocks alive at once)
    # - "ma" (max bytes alive at once)
    # - "mcl" (max cost lifetime: size * lifetime)
    # - "al" (accumulated lifetime)

    pps = data.get("pps", [])
    if not pps:
        print("No program points found in JSON.")
        return

    print(f"Loaded {len(pps)} allocation points.")

    # Sort by Total Size
    print("\n=== Top 10 Allocations by Total Size (Churn) ===")
    pps.sort(key=lambda x: x.get("s", 0), reverse=True)
    for i, pp in enumerate(pps[:10]):
        size = pp.get("s", 0)
        count = pp.get("b", 0)
        print(f"#{i+1}: {size:,} bytes over {count:,} allocations")
        # We assume backtrace indices are in "bk" and symbols in "ftbl" (function table)
        # But DHAT format might just provide raw backtrace indices.
        # Typically DHAT output is best viewed in viewer, but we can dump simple stats.
        # Let's try to print the backtrace if available/resolved?
        # Actually DHAT json usually has a separate list of frames.
        # For now, we will just show the stats. To see WHICH code, we need to map backticks.
        # DHAT's viewer parses this.
        # Let's stick to identifying IF we have high churn.

    # Sort by Count (Needless Allocations?)
    print("\n=== Top 10 Allocations by Count ===")
    pps.sort(key=lambda x: x.get("b", 0), reverse=True)
    for i, pp in enumerate(pps[:10]):
        size = pp.get("s", 0)
        count = pp.get("b", 0)
        avg_size = size / count if count > 0 else 0
        print(
            f"#{i+1}: {count:,} allocations (Total: {size:,} bytes, Avg: {avg_size:.1f} bytes)"
        )

    # "Short-lived" heuristic: High count, but low Max Alive (ma) or Max Blocks (mb)
    # If we allocate 100k times but only 1 is alive at a time, it's temporary churn.
    print("\n=== Top Short-Lived / Temporary Churn Candidates ===")
    # Filter: > 1000 allocs, and max_blocks < 1% of total_blocks
    candidates = []
    for pp in pps:
        count = pp.get("b", 0)
        max_blocks = pp.get("mb", 0)
        if count > 1000 and max_blocks < (count * 0.01):
            candidates.append(pp)

    candidates.sort(key=lambda x: x.get("b", 0), reverse=True)
    for i, pp in enumerate(candidates[:10]):
        count = pp.get("b", 0)
        max_blocks = pp.get("mb", 0)
        size = pp.get("s", 0)
        print(
            f"#{i+1}: {count:,} allocs (Max alive: {max_blocks}). Total: {size:,} bytes."
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Analyze DHAT heap profile.")
    parser.add_argument("file", help="Path to dhat-heap.json")
    args = parser.parse_args()

    analyze_dhat(args.file)
