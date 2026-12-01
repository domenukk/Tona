import os
from pathlib import Path
import signal
import subprocess
import sys
import time

REPO_ROOT = Path(__file__).resolve().parent.parent


def main():
    os.chdir(REPO_ROOT)
    # 1. Build release first to ensure it's ready and we don't profile the build
    print("Building release mode...")
    build_res = subprocess.run(["cargo", "build", "--release", "-j", "4"], check=False)
    if build_res.returncode != 0:
        print("Build failed.")
        sys.exit(1)

    profile_file = "profile.json"
    if os.path.exists(profile_file):
        os.remove(profile_file)

    # 2. Run samply
    cmd = [
        "samply",
        "record",
        "--save-only",
        "--output",
        profile_file,
        "--",
        "./target/release/tonarack_bin",
    ]

    print("Starting profiler (running for 15 seconds)...")
    process = subprocess.Popen(cmd, preexec_fn=os.setsid)
    try:
        try:
            time.sleep(15)
        except KeyboardInterrupt:
            print("\nInterrupted by user, stopping...")
    finally:
        print(f"Stopping profiler (PID {process.pid})...")
        try:
            os.killpg(os.getpgid(process.pid), signal.SIGINT)
        except ProcessLookupError:
            print("Process already exited.")

        try:
            process.wait(timeout=30)
        except subprocess.TimeoutExpired:
            print("Profiler didn't exit, killing...")
            try:
                os.killpg(os.getpgid(process.pid), signal.SIGKILL)
            except ProcessLookupError:
                print("Process group already terminated.")
            process.wait(timeout=10)

    if not os.path.exists(profile_file):
        print(f"Error: {profile_file} was not generated.")
        sys.exit(1)

    print(f"Profile saved to {profile_file}")

    # 3. Analyze
    print("Running analysis...")
    analyze_script = os.path.join(os.path.dirname(__file__), "analyze_samply.py")
    subprocess.run([sys.executable, analyze_script, profile_file], check=True)


if __name__ == "__main__":
    main()
