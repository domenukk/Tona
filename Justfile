# Justfile for Tona

mem_limit := "12G"
sandbox := "scripts/cgroup_run.sh " + mem_limit + " -- "
remap_rustflags := '--remap-path-prefix=$HOME=/build --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=.'
wasm_rustflags := '--cfg getrandom_backend="wasm_js" -C target-feature=+atomics,+bulk-memory,+mutable-globals,+simd128 -C link-arg=--max-memory=2147483648 -C link-arg=--shared-memory -C link-arg=--import-memory -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size -C link-arg=--export=__tls_align -C link-arg=--export=__tls_base -C link-arg=--export=__heap_base'
wasm_opt_feature_flags := "--low-memory-unused --enable-reference-types --enable-multivalue --enable-bulk-memory --enable-simd --enable-mutable-globals --enable-nontrapping-float-to-int --enable-sign-ext --strip-debug"
wasm_opt_flags := "-Oz " + wasm_opt_feature_flags
wasm_mt_target_dir := env_var_or_default("TONARACK_WASM_TARGET_DIR", "target/wasm_mt")
wasm_nightly := env_var_or_default("TONA_NIGHTLY_TOOLCHAIN", "nightly")

# Run any command inside a memory-bounded cgroup sandbox
cgroup +cmd:
    scripts/cgroup_run.sh {{ mem_limit }} -- {{ cmd }}

# Run the game natively (Debug)
run:
    cargo run -j 4

# Run the game natively with O3 speed and zero LTO link stall (`perf-dev`)
run-perf-dev:
    cargo run --profile perf-dev -j 4

# Run the game natively (Release)
run-release:
    RUSTFLAGS="{{ remap_rustflags }}" cargo run --release -j 4

# Build portable native release server, CLI tools, TonaRack, host daemons, and FFI libraries with host paths stripped
build-release-portable:
    python3 -B scripts/build_release_portable.py

# Fast local WASM dev iteration (`wasm-fast`, isolated target dir, skips wasm-opt & gzip)
wasm-fast:
    CARGO_TARGET_DIR='{{ wasm_mt_target_dir }}' RUSTFLAGS='{{ wasm_rustflags }}' cargo +{{ wasm_nightly }} build -Z build-std=panic_abort,std --profile wasm-fast --target wasm32-unknown-unknown -p tonarack --bin tonarack_bin -j 4
    wasm-bindgen --out-dir ./out --target web --out-name tonarack {{ wasm_mt_target_dir }}/wasm32-unknown-unknown/wasm-fast/tonarack_bin.wasm
    rm -f ./out/tonarack_bg.wasm.gz ./out/tonarack.js.gz ./out/tonarack_bg.wasm.br ./out/tonarack.js.br
    python3 scripts/serve_wasm.py --root .

# Build and serve WASM (Debug, isolated target dir, skips slow compression and clears stale .gz/.br)
wasm:
    CARGO_TARGET_DIR='{{ wasm_mt_target_dir }}' RUSTFLAGS='{{ wasm_rustflags }}' cargo +{{ wasm_nightly }} build -Z build-std=panic_abort,std --target wasm32-unknown-unknown -p tonarack --bin tonarack_bin -j 4
    wasm-bindgen --out-dir ./out --target web --out-name tonarack {{ wasm_mt_target_dir }}/wasm32-unknown-unknown/debug/tonarack_bin.wasm
    rm -f ./out/tonarack_bg.wasm.gz ./out/tonarack.js.gz ./out/tonarack_bg.wasm.br ./out/tonarack.js.br
    python3 scripts/serve_wasm.py --root .

# Run WASM headless test (isolated target dir, skips slow compression and clears stale .gz/.br)
test-wasm-headless:
    CARGO_TARGET_DIR='{{ wasm_mt_target_dir }}' RUSTFLAGS='{{ wasm_rustflags }}' cargo +{{ wasm_nightly }} build -Z build-std=panic_abort,std --target wasm32-unknown-unknown -p tonarack --bin tonarack_bin -j 4
    wasm-bindgen --out-dir ./out --target web --out-name tonarack {{ wasm_mt_target_dir }}/wasm32-unknown-unknown/debug/tonarack_bin.wasm
    rm -f ./out/tonarack_bg.wasm.gz ./out/tonarack.js.gz ./out/tonarack_bg.wasm.br ./out/tonarack.js.br
    npx playwright test e2e/tonarack_and_tona_browser_screenshots.spec.ts --workers=1

# Build WASM (Release: fat LTO + single CGU + wasm-opt -Oz --converge + gzip -9 & brotli -9 per docs/web_bundles.md)
wasm-build-release:
    wasm-opt --version
    wasm-strip --version
    CARGO_TARGET_DIR='{{ wasm_mt_target_dir }}' RUSTFLAGS='{{ wasm_rustflags }}'" {{ remap_rustflags }} -Z location-detail=none" cargo +{{ wasm_nightly }} build -Z build-std=panic_abort,std -Z build-std-features=optimize_for_size --profile wasm-release --config 'profile.wasm-release.lto="fat"' --config 'profile.wasm-release.codegen-units=1' --target wasm32-unknown-unknown -p tonarack --bin tonarack_bin -j 4
    wasm-bindgen --out-dir ./out --target web --out-name tonarack {{ wasm_mt_target_dir }}/wasm32-unknown-unknown/wasm-release/tonarack_bin.wasm
    BINARYEN_CORES="${BINARYEN_CORES:-4}" wasm-opt -Oz --converge --enable-threads {{ wasm_opt_feature_flags }} ./out/tonarack_bg.wasm -o ./out/tonarack_bg.wasm
    wasm-strip ./out/tonarack_bg.wasm
    if [ "${TONA_SKIP_WASM_GZIP:-0}" != "1" ]; then gzip -9 -k -f ./out/tonarack_bg.wasm ./out/tonarack.js && node -e 'const fs=require("node:fs"),z=require("node:zlib");for(const p of process.argv.slice(1))fs.writeFileSync(p+".br",z.brotliCompressSync(fs.readFileSync(p),{params:{[z.constants.BROTLI_PARAM_QUALITY]:9}}));' ./out/tonarack_bg.wasm ./out/tonarack.js; fi

# Build and serve WASM (Release)
wasm-release: wasm-build-release
    python3 scripts/serve_wasm.py --root .

# Build wasm-opt + stripped + gzip/brotli-compressed WASM SDK and TypeScript web embedding examples
wasm-embed:
    {{ sandbox }}npm run build:wasm:embed
    npm run build:embed

# Run tonband-wasm Rust tests and Chromium Playwright E2E suite for web embedding examples
test-web-embed:
    {{ sandbox }}cargo test -p tonband-wasm -j 4 -- --test-threads=2
    npx playwright test e2e/web_embedding_examples.spec.ts --workers=1

# Verify all 14 publishable crates.io packages and the tonband npm tarball
check-release:
    python3 -B scripts/verify_release_packages.py --fast
    (cd examples/web_embedding/pkg && npm pack --dry-run)

# Assemble the server-less static site (`tondaw` or standalone `tonarack`) from existing web builds into dist/static-site
static-site base_href="/" mode="tondaw":
    python3 -B scripts/build_static_site.py --mode {{ mode }} --base-href {{ base_href }}

# Build and assemble a standalone TonaRack GitHub Pages SPA bundle into dist/static-site
static-site-tonarack base_href="/":
    npm run build:worker
    just wasm-build-release
    python3 -B scripts/build_static_site.py --mode tonarack --base-href {{ base_href }}

# Publish all 14 publishable workspace crates to crates.io step by step in topological wave order, cleaning staging artifacts between crates to avoid running out of disk space (e.g. `just publish`, `just publish --list`, `just publish --dry-run`, `just publish --from-wave 2`)
publish *args="":
    python3 -B scripts/publish_crates.py {{ args }}

# Install dependencies (wasm-bindgen-cli pinned to Cargo.lock)
install-deps:
    cargo install wasm-bindgen-cli --version 0.2.130 --locked

# Run clippy
lint-clippy:
    cargo clippy --workspace --all-targets --all-features -j 4 -- -D warnings

# Run dylint
lint-bevy:
    bevy lint

# Format all code (Rust, Tona, Dart, Python, TOML, Justfile, JSON, Markdown)
fmt:
    just fmt-rust & \
    just fmt-tona & \
    just fmt-dart & \
    just fmt-python & \
    just fmt-toml & \
    just fmt-justfile & \
    just fmt-json & \
    just fmt-markdown & \
    wait

fmt-rust:
    cargo +nightly fmt
    cargo +nightly fmt --manifest-path crates/tonband-au-host/Cargo.toml
    cargo +nightly fmt --manifest-path crates/tonband-clap-host/Cargo.toml
    cargo +nightly fmt --manifest-path crates/tonband-plugin-host/Cargo.toml

fmt-tona:
    if [ -x ./target/release/tona-fmt ]; then ./target/release/tona-fmt crates/tonalang/stdlib crates/tonalang/examples examples; else cargo run -q -j 4 -p tonalang --bin tona-fmt -- crates/tonalang/stdlib crates/tonalang/examples examples; fi

fmt-tona-check:
    if [ -x ./target/release/tona-fmt ]; then ./target/release/tona-fmt --check crates/tonalang/stdlib crates/tonalang/examples examples; else cargo run -q -j 4 -p tonalang --bin tona-fmt -- --check crates/tonalang/stdlib crates/tonalang/examples examples; fi

fmt-dart:
    dart format tona/lib tona/test

fmt-dart-check:
    dart format --output=none --set-exit-if-changed tona/lib tona/test

fmt-python:
    find . -not -path "*/node_modules/*" -not -path "*/target/*" -not -path "*/.git/*" -name "*.py" -exec black {} +

fmt-toml:
    taplo fmt

fmt-justfile:
    just --fmt --unstable -f Justfile

fmt-markdown:
    if [ -x ./node_modules/.bin/prettier ]; then ./node_modules/.bin/prettier --write "**/*.md"; else npx --yes prettier@3 --write "**/*.md"; fi

# Format JSON files
fmt-json:
    python3 scripts/format_json.py

lint: lint-clippy check-modules check-presets check-quality
    cargo +nightly fmt --check
    cargo +nightly fmt --manifest-path crates/tonband-au-host/Cargo.toml --check
    cargo +nightly fmt --manifest-path crates/tonband-clap-host/Cargo.toml --check
    cargo +nightly fmt --manifest-path crates/tonband-plugin-host/Cargo.toml --check
    just fmt-tona-check
    just fmt-dart-check
    python3 -B scripts/check_no_studio_mocks.py
    python3 -B scripts/check_unused_docs.py
    python3 -B scripts/verify_skills.py
    python3 -B scripts/lint_hygiene.py --self-test
    python3 -B scripts/lint_hygiene.py

# Run fast_math tests for both std and no_std
test:
    cargo test --package tonband --test fast_math_tests -j 4 -- --test-threads=2
    cargo test --package tonband --test fast_math_tests --no-default-features -j 4 -- --test-threads=2
    cargo test --package tonband --test engine_test -j 4 -- --test-threads=2
    cargo test --package tonband --test engine_test --no-default-features --features std -j 4 -- --test-threads=2
    cargo test --package tonband --test engine_test --no-default-features -j 4 -- --test-threads=2

# Check tonband on ARM Cortex-M4F and RP2350 Cortex-M33 (no-std)
check-arm:
    cd crates/tonband && cargo check --lib --target thumbv7em-none-eabihf --no-default-features -j 4
    cd crates/tonband && cargo check --lib --target thumbv8m.main-none-eabihf --no-default-features -j 4

# Run all workspace tests and ARM no_std target checks
test-all:
    {{ sandbox }}cargo clippy --workspace --all-targets --all-features -j 4 -- -D warnings
    RUST_BACKTRACE=1 {{ sandbox }}cargo test --workspace --exclude tona-studio-native -j 4 -- --test-threads=2 --skip test_all_presets_produce_audio --skip verify_all_presets_audio_generation
    RUST_BACKTRACE=1 {{ sandbox }}cargo test -p tona-studio-native --lib -j 4 -- --test-threads=2
    RUST_BACKTRACE=1 {{ sandbox }}cargo test -p tonband -p tonalang --features std -j 4 -- --test-threads=2 --skip test_all_presets_produce_audio --skip verify_all_presets_audio_generation
    {{ sandbox }}cargo test --test presets -j 4 -- --test-threads=2
    {{ sandbox }}cargo test --package tonband --test fast_math_tests --no-default-features -j 4 -- --test-threads=2
    just check-arm

# Run the native headless simulator for performance testing
simulate duration="10" preset="CyberpunkBass":
    RUSTFLAGS="{{ remap_rustflags }}" cargo run --release -j 4 --bin simulator -- {{ duration }} {{ preset }}

# Synchronize port documentation
sync-ports:
    python3 scripts/sync_ports.py

# Check module health (registration, tests, documentation)
check-modules:
    python3 scripts/check_modules.py

# Check preset coverage and registration
check-presets:
    python3 scripts/check_preset_coverage.py

# Validate mandatory ports in presets
check-presets-validation:
    cargo test --test preset_validation_test -j 4 -- --test-threads=2

# Run static quality checks (unused vars, unsafe comments)
check-quality:
    @echo "Checking for unused variables..."
    @python3 scripts/find_unused_vars.py crates/tonarack/src
    @echo "Checking for unsafe blocks without safety comments..."
    @python3 scripts/find_unsafe.py crates --ignore-safe

# Lint + test the excluded host daemon crates (each is its own workspace).
check-hosts:
    #!/usr/bin/env bash
    set -euo pipefail
    for c in tonband-au-host tonband-clap-host tonband-plugin-host; do
        echo "::: checking $c :::"
        cargo +nightly fmt --manifest-path "crates/$c/Cargo.toml" --check
        cargo clippy --manifest-path "crates/$c/Cargo.toml" --all-targets -j 4 -- -D warnings
        cargo test --manifest-path "crates/$c/Cargo.toml" -j 4 -- --test-threads=2
    done

# Build a signed, 16 KiB-aligned Android release APK for TonaRack modular synth.
apk:
    python3 scripts/build_android_apk.py --profile release --output target/android/tonarack.apk

# Build and install the TonaRack Android release APK onto the connected ADB device.
apk-install:
    python3 scripts/build_android_apk.py --profile release --output target/android/tonarack.apk --install

ci: lint test-all check-hosts
