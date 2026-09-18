# Test fixtures

## `spl_memo.so`

SPL Memo v2 (`MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr`), 74,800 bytes. Loaded under LOADER_V2
by `helpers::add_memo_program`; used by the `refund` / `refund_foreign` suites for the L-02 memo CPI.

## `lifi_intents_settler.so`

LiFi's OIF `InputSettlerEscrow` (`LiFiRp8RM7nJUZyUYC9FPPpDr7sAy5XPfBN6ABzBgT7`), dumped from mainnet.

| | |
|---|---|
| Size | 480,792 bytes |
| sha256 | `c096bc41fb864a72278a999be8d7c371cfcc851d9187b9c70a8ea144bca77da1` |
| ProgramData | `FS5T51oaMbFBA6jafnr9tz3pmhLzTUgURJrSLGX4FbW9` |
| Dumped | 2026-09-17, `-u mainnet-beta` |
| Loader | LOADER_V3 (upgradeable) |

The `execute_bridge` suite runs the carrier's **real** program rather than a mock, so the account
constraints, the Borsh order encoding and the escrow-PDA derivation the tests rely on are the
carrier's own. `helpers::settler_elf_sha256_is_pinned` fails if the committed bytes change.

**The settler is upgradeable** (authority `DED5bXSyFUL8YDFF8jZ5o7Aj7vpzhKvS8CgKw6MYHQY1`), so the
deployed program can move out from under this fixture. Re-dump periodically:

```bash
scripts/dump-settler.sh
```

The script refuses to overwrite silently: a changed hash means the carrier shipped a new build, and
the arm in `src/bridge/lifi_intents.rs` must be re-verified against it (offsets, account order,
`open` discriminator) before the fixture is updated.

## `lifi_intents_open_sponsored.bin`

The 393-byte `open` instruction data of a live `li.quest` lifiIntents route — 20 USDC on Solana to
USDC on Base, `fromAddress` an off-curve intent PDA, `svmSponsor` the executor. Captured 2026-09-16;
byte-identical in shape to the mainnet `open` at slot 447542629
(`5SB7LgJGifpAyAZBwhVwTAnbbSCnWTYNBFLHDvhxKvBVZKw8at4fHSkcc6bfgxF97Wew6rsKjePXobBTYSSHSYZh`).

Used two ways: `src/bridge/lifi_intents.rs` decodes it directly in unit tests, and
`helpers::OpenParams::captured` rebuilds orders from its oracle, settler and exclusive-solver
context so the integration tests present the settler the shape it sees in production.

Field offsets after the 8-byte discriminator: `user` 8, `nonce` 40, `origin_chain_id` 56,
`expires` 72, `fill_deadline` 76, `input_oracle` 80, `input.token` 112, `input.amount` 144,
`outputs.len` 152, `outputs[0]` 156. The wider capture set (raw RPC responses, decode and
wrap-measurement scripts) lives in the monorepo at `docs/solana-program/fixtures/lifiintents/`.
