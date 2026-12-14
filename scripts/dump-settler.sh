#!/usr/bin/env bash
# Re-dumps the lifiIntents settler ELF and checks it against the committed fixture.
#
# The settler is an UPGRADEABLE program, so the bytes the execute_bridge suite
# tests against can change without notice. A hash mismatch is not a failure to
# paper over: it means the carrier shipped a new build, and the arm in
# src/bridge/carriers/lifi_intents.rs must be re-verified against it — instruction
# discriminator, order layout and account order — before the fixture moves.
set -euo pipefail

PROGRAM_ID=LiFiRp8RM7nJUZyUYC9FPPpDr7sAy5XPfBN6ABzBgT7
PINNED=c096bc41fb864a72278a999be8d7c371cfcc851d9187b9c70a8ea144bca77da1
FIXTURE="$(dirname "$0")/../tests/fixtures/lifi_intents_settler.so"
TMP="$(mktemp -t lifi_intents_settler.XXXXXX.so)"
trap 'rm -f "$TMP"' EXIT

solana program dump "$PROGRAM_ID" "$TMP" -u mainnet-beta >/dev/null
ACTUAL=$(shasum -a 256 "$TMP" | awk '{print $1}')

if [ "$ACTUAL" = "$PINNED" ]; then
  echo "settler unchanged ($ACTUAL)"
  exit 0
fi

cat >&2 <<MSG
settler ELF CHANGED
  pinned: $PINNED
  onchain: $ACTUAL

The deployed carrier is not the program the tests were written against. Before
updating the fixture, re-verify src/bridge/carriers/lifi_intents.rs against the new build:
  - the 'open' discriminator
  - the StandardOrder field offsets
  - the 11-account order, especially order_context (4) and custody (6)
Then copy the dump over $FIXTURE, update the pin here and in tests/fixtures/README.md,
and re-run: SBF_OUT_DIR=target/deploy cargo test --test execute_bridge
MSG
exit 1
