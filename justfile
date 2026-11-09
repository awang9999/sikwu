# Verification bar (NFR-6 / docs/tasks.md): build, test, clippy with zero
# warnings, formatting, and docs. Run with `just check`.

check:
    cargo build
    cargo test
    cargo clippy --all-targets
    cargo fmt --check
    cargo doc --no-deps
