#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"
capped() { systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 -q "$@"; }

cargo fmt --all --check
capped cargo clippy --locked --workspace --all-targets -- -D warnings
capped cargo test --locked --workspace
secrets_scale_budgets() {
    capped cargo test --locked --release -p imagebank-core --lib secrets::keyed_scale_tests -- --include-ignored
}
secrets_scale_budgets
RUSTDOCFLAGS="-D warnings" capped cargo doc --locked --workspace --no-deps

status=0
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
exit "$status"
