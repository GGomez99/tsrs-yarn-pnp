#!/bin/sh
# Regenerates crates/tsrs_lsproto/tests/testdata/oracle.txt: random values of every protocol type (from the Go
# types, by reflection), mutated variants and edge cases, each with Go's json.Unmarshal + json.Marshal result.
# tests/oracle.rs checks that tsrs_lsproto gives the same result for every line.
set -e -o pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
BIN=${TSRS_WORK:-$ROOT/../..}/bin
node "$HERE/gen_registry.mjs"
mkdir -p "$ROOT/ts-ref/tsc/cmd/tsrs-oracle-lsproto"
cp "$HERE/main.go" "$HERE/registry_gen.go" "$ROOT/ts-ref/tsc/cmd/tsrs-oracle-lsproto/"
(cd "$ROOT/ts-ref/tsc" && GOTOOLCHAIN=auto go build -o "$BIN/tsrs-oracle-lsproto" ./cmd/tsrs-oracle-lsproto)
OUT="$ROOT/crates/tsrs_lsproto/tests/testdata"
mkdir -p "$OUT"
# The reference branch accepts `zip:` for the same shape as `file:` (lsproto.DocumentUri.FileName), which
# the pinned Go cannot express: it leaves an unknown scheme escaped. The generated fixture therefore
# leaves those inputs out, and they are pinned by `zip_uris_parse_to_their_archive_paths` in
# crates/tsrs_lsproto/tests/integration/lsp_test.rs instead. The excluded set is listed here and
# asserted — against the input column of the generated lines, which are "<input>\t<Go result>" — so an
# input added to uris.txt without updating this list fails the generator rather than silently losing
# its coverage. This step runs before the oracle fixture is written, so a failure leaves both fixtures
# as they were instead of refreshing one and leaving the other stale.
EXCLUDED_ZIP_INPUTS='zip://'
GENERATED_FILENAMES=$(mktemp)
trap 'rm -f "$GENERATED_FILENAMES"' EXIT
"$BIN/tsrs-oracle-lsproto" filename < "$HERE/uris.txt" > "$GENERATED_FILENAMES"
EXCLUDED=$(grep '^zip:' "$GENERATED_FILENAMES" | cut -f1 || true)
if [ "$EXCLUDED" != "$EXCLUDED_ZIP_INPUTS" ]; then
  echo "run.sh: the zip: inputs the pinned Go cannot express changed" >&2
  printf 'expected:\n%s\nfound:\n%s\n' "$EXCLUDED_ZIP_INPUTS" "$EXCLUDED" >&2
  echo "pin the new case in crates/tsrs_lsproto/tests/integration/lsp_test.rs and list it here" >&2
  exit 1
fi
grep -v '^zip:' "$GENERATED_FILENAMES" > "$OUT/filename.txt"

TMP=$(mktemp)
trap 'rm -f "$TMP" "$TMP.out"' EXIT
{ "$BIN/tsrs-oracle-lsproto" gen 1 2 | node "$HERE/mutate.mjs"; cat "$HERE/edge_cases.txt"; } > "$TMP"
"$BIN/tsrs-oracle-lsproto" check < "$TMP" > "$TMP.out"
paste "$TMP" "$TMP.out" > "$OUT/oracle.txt"
rm -f "$TMP" "$TMP.out"
wc -l "$OUT/oracle.txt"
