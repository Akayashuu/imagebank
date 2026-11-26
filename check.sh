#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

if systemd-run --user --scope -q true >/dev/null 2>&1; then
    memory_cap=(systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 -q)
else
    memory_cap=()
    echo "check.sh: systemd-run --user is unavailable, the checks run without a memory cap" >&2
fi

capped() {
    "${memory_cap[@]}" "$@"
}

run_fmt() {
    cargo fmt --all --check
}

run_clippy() {
    capped cargo clippy --locked --workspace --all-targets -- -D warnings
}

run_test() {
    capped cargo test --locked --workspace
}

run_doc() {
    RUSTDOCFLAGS="-D warnings" capped cargo doc --locked --workspace --no-deps
}

run_deny() {
    capped cargo deny --locked check
}

run_machete() {
    capped cargo machete
}

run_rules() {
    local status=0
    local file lines
    while IFS= read -r file; do
        lines=$(wc -l < "$file")
        if (( lines > 500 )); then
            echo "$file: $lines lines, the limit is 500" >&2
            status=1
        fi
    done < <(find crates -name '*.rs')
    if find crates -name '*.rs' -print0 | xargs -0 -r perl scripts/plain-comments.pl; then :; else
        echo "plain // comments are not allowed, rustdoc only (string, char and block comment spans are skipped; a multi-line string or block comment is not tracked)" >&2
        status=1
    fi
    if grep -rnE '#!?\[(allow|expect)\(' crates --include='*.rs'; then
        echo "lints are fixed, never silenced" >&2
        status=1
    fi
    if grep -rnP '[\x{2013}\x{2014}]' --include='*.rs' --include='*.md' --include='*.toml' --include='*.sh' --include='*.pl' --exclude-dir=.git .; then
        echo "no en or em dash as punctuation" >&2
        status=1
    fi
    if grep -rnP '[\x{2013}\x{2014}]' .githooks; then
        echo "no en or em dash as punctuation" >&2
        status=1
    fi
    return "$status"
}

case "${1:-all}" in
    fmt) run_fmt ;;
    clippy) run_clippy ;;
    test) run_test ;;
    doc) run_doc ;;
    rules) run_rules ;;
    deny) run_deny ;;
    machete) run_machete ;;
    all)
        run_fmt
        run_clippy
        run_test
        run_doc
        run_rules
        run_deny
        run_machete
        ;;
    *)
        echo "usage: check.sh [fmt|clippy|test|doc|rules|deny|machete|all]" >&2
        exit 2
        ;;
esac
