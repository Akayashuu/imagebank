#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

cap_limits=(-p MemoryMax=6G -p MemorySwapMax=0)
memory_cap=()

if [[ "${IMAGEBANK_UNCAPPED:-}" == 1 ]]; then
    echo "check.sh: IMAGEBANK_UNCAPPED=1, the checks run without a memory cap" >&2
elif [[ -v IMAGEBANK_UNCAPPED ]]; then
    echo "check.sh: IMAGEBANK_UNCAPPED must be exactly 1 to run without a memory cap, got '$IMAGEBANK_UNCAPPED'" >&2
    exit 1
elif probe_error=$(systemd-run --user --scope "${cap_limits[@]}" -q true 2>&1); then
    memory_cap=(systemd-run --user --scope "${cap_limits[@]}" -q)
elif [[ "${GITHUB_ACTIONS:-}" == true ]]; then
    echo "check.sh: systemd-run --user cannot cap memory on this runner, the checks run without a memory cap" >&2
else
    echo "check.sh: systemd-run --user cannot cap memory, refusing to run uncapped (set IMAGEBANK_UNCAPPED=1 to run without a cap): $probe_error" >&2
    exit 1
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

run_secrets_budgets() {
    capped cargo test --locked --release -p imagebank-core --lib secrets::keyed_scale_tests -- --include-ignored
}

grep_rule() {
    local label=$1
    shift
    local grep_status=0
    grep "$@" || grep_status=$?
    case $grep_status in
        0)
            echo "$label" >&2
            return 1
            ;;
        1)
            return 0
            ;;
        *)
            echo "$label: grep exited with status $grep_status, the check could not run" >&2
            return 1
            ;;
    esac
}

dash_rule() {
    local status=0
    local file ext head_hex
    declare -A image_magic=(
        [png]='^89504e470d0a1a0a'
        [jpg]='^ffd8ff'
        [jpeg]='^ffd8ff'
        [gif]='^47494638(37|39)61'
        [webp]='^52494646[0-9a-f]{8}57454250'
        [avif]='^[0-9a-f]{8}66747970(61766966|61766973)'
        [ico]='^00000100'
    )
    while IFS= read -r -d '' file; do
        ext=${file##*.}
        ext=${ext,,}
        if [[ -n "${image_magic[$ext]:-}" ]]; then
            head_hex=$(od -An -tx1 -N12 < "$file" 2>/dev/null | tr -d ' \n') || head_hex=
            if [[ "$head_hex" =~ ${image_magic[$ext]} ]]; then
                continue
            fi
            echo "$file: named as $ext but its first bytes are not that format, it is not scanned as an image" >&2
            status=1
            continue
        fi
        if ! iconv -f UTF-8 -t UTF-8 < "$file" >/dev/null 2>&1; then
            echo "$file: not valid UTF-8 (or unreadable), the dash check cannot read it" >&2
            status=1
            continue
        fi
        if ! LC_ALL=C grep_rule "$file: en or em dash as punctuation" -anP '\xE2\x80[\x93\x94]' "$file"; then
            status=1
        fi
    done < <(find . \( -name .git -o -name target \) -prune -o -type f -print0)
    return "$status"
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
    if ! grep_rule "lints are fixed, never silenced" -rnE '#!?\[(allow|expect)\(' crates --include='*.rs'; then
        status=1
    fi
    if ! grep_rule "the upload reader depends on nothing in routes, routes depends on it" -rn 'crate::routes' crates/imagebank-server/src/upload.rs crates/imagebank-server/src/upload; then
        status=1
    fi
    if ! dash_rule; then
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
    secrets-budgets) run_secrets_budgets ;;
    all)
        run_fmt
        run_clippy
        run_test
        run_doc
        run_rules
        run_deny
        run_machete
        run_secrets_budgets
        ;;
    *)
        echo "usage: check.sh [fmt|clippy|test|doc|rules|deny|machete|secrets-budgets|all]" >&2
        exit 2
        ;;
esac
