#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"
capped() { systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 -q "$@"; }

cargo fmt --all --check
capped cargo clippy --locked --workspace --all-targets -- -D warnings
capped cargo test --locked --workspace
RUSTDOCFLAGS="-D warnings" capped cargo doc --locked --workspace --no-deps

status=0
while IFS= read -r file; do
    lines=$(wc -l < "$file")
    if (( lines > 500 )); then
        echo "$file: $lines lines, the limit is 500" >&2
        status=1
    fi
done < <(find crates -name '*.rs')
if grep -rnP '(^|[\s;{}(,])//(?:/{2}|[^/!]|$)' crates --include='*.rs'; then
    echo "plain // comments are not allowed, rustdoc only" >&2
    status=1
fi
if grep -rnE '#!?\[(allow|expect)\(' crates --include='*.rs'; then
    echo "lints are fixed, never silenced" >&2
    status=1
fi
if grep -rnP '[\x{2013}\x{2014}]' --include='*.rs' --include='*.md' --include='*.toml' --exclude-dir=.git .; then
    echo "no en or em dash as punctuation" >&2
    status=1
fi
exit "$status"
