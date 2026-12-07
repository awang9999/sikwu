# Verification bar (NFR-6 / docs/tasks.md): build, test, clippy with zero
# warnings, formatting, and docs. Run with `just check`.

check:
    cargo build
    cargo test
    cargo clippy --all-targets
    cargo fmt --check
    cargo doc --no-deps

# Play the interactive REPL (the `repl/` crate — no feature flag needed;
# the engine stays terminal-free). Extra args pass through: just repl --seed 123
repl *args:
    cargo run -p sikwu-repl -- {{args}}
