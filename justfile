# Verification bar (NFR-6 / docs/tasks.md): build, test, clippy with zero
# warnings, and formatting. Run with `just check`.

check:
    cargo build
    cargo test
    cargo clippy --all-targets
    cargo fmt --check
