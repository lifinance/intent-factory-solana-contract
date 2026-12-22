# Test fixtures

## `spl_memo.so`

SPL Memo v2 (`MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr`), 74,800 bytes. Loaded under LOADER_V2
by `helpers::add_memo_program`; used by the `refund` / `refund_foreign` suites for the L-02 memo CPI.

## `lifi_intents_settler.so`

LiFi's OIF `InputSettlerEscrow` (`LiFiRp8RM7nJUZyUYC9FPPpDr7sAy5XPfBN6ABzBgT7`), dumped from mainnet.

| | |
|---|---|
| Size | 508,368 bytes |
| sha256 | `0ff71fad56bf32707307ca8620e21191c13942c7a9cf22f4a64da596b52503ff` |
| ProgramData | `FS5T51oaMbFBA6jafnr9tz3pmhLzTUgURJrSLGX4FbW9` |
| Dumped | 2026-12-22, `-u mainnet-beta` |
| Last deployed | slot `449705871`, 2026-09-23 12:39:08 UTC |
| Loader | LOADER_V3, upgrade authority `none` |

It replaced the dump of 2026-09-17 (480,792 bytes, `c096bc41…`), which predated that deployment. The
whole `execute_bridge` suite passes against both builds, and the settler's config account
(`Cj3mSoPJtgi5bubC9rLz8oM1DuXoJj97RMw1uC6ev9zm`) is unchanged.

The `execute_bridge` suite runs the carrier's **real** program rather than a mock, so the account
constraints, the Borsh order encoding and the escrow-PDA derivation the tests rely on are the
carrier's own. `execute_bridge::settler_elf_sha256_is_pinned` fails if the committed bytes change.

**The settler was upgradeable** (authority `DED5bXSyFUL8YDFF8jZ5o7Aj7vpzhKvS8CgKw6MYHQY1`) and had no
upgrade authority when this dump was taken, so the deployed program can no longer move out from under
this fixture. The check stays cheap to run:

```bash
scripts/dump-settler.sh
```

The script refuses to overwrite silently: a changed hash means the carrier shipped a new build, and
`src/bridge/lifi_intents.rs` must be re-verified against it (offsets, account order,
`open` discriminator) before the fixture is updated.

## `lifi_intents_open_sponsored.bin`

The 393-byte `open` instruction data of a live `li.quest` lifiIntents route — 20 USDC on Solana to
USDC on Base, `fromAddress` an off-curve intent PDA, `svmSponsor` the executor. Captured 2026-09-16;
byte-identical in shape to the mainnet `open` at slot 447542629
(`5SB7LgJGifpAyAZBwhVwTAnbbSCnWTYNBFLHDvhxKvBVZKw8at4fHSkcc6bfgxF97Wew6rsKjePXobBTYSSHSYZh`).

Its two oracle fields are not the captured ones. The capture named the Polymer pair, which LiFi retired
on Solana, and no live order naming the Wormhole pair existed on 2026-12-22. Bytes 80..112
(`input_oracle`) now hold the Wormhole oracle's state account and bytes 156..188 (`outputs[0].oracle`)
Base's Wormhole oracle; every other byte is the capture's. LiFi's order service builds the same `open`,
with the same eleven accounts, for either oracle. Replace the file with a live capture when one exists.

Used two ways: `src/bridge/lifi_intents.rs` decodes it directly in unit tests, and
`helpers::OpenParams::captured` rebuilds orders from its oracle, settler and exclusive-solver
context so the integration tests present the settler the shape it sees in production.

Field offsets after the 8-byte discriminator: `user` 8, `nonce` 40, `origin_chain_id` 56,
`expires` 72, `fill_deadline` 76, `input_oracle` 80, `input.token` 112, `input.amount` 144,
`outputs.len` 152, `outputs[0]` 156. The wider capture set (raw RPC responses, decode and
wrap-measurement scripts) lives in the monorepo at `docs/solana-program/fixtures/lifiintents/`.

## `v2-vectors.json`

Wire vectors for the TypeScript SDK (`@intent-factory/solana-program-sdk` in the intent-factory
monorepo), written and asserted by `tests/v2_vectors.rs`. Each vector is an `execute_bridge` or
`refund_foreign_bridge` instruction encoded from the fixed inputs recorded beside it and processed
successfully against the program ELF under Mollusk in the same test — so an SDK that reproduces the
bytes reproduces bytes the program accepted. The file is byte-stable (no serde; a deterministic
writer) and is copied verbatim into `packages/solana-program-sdk/test/fixtures/`. After a layout
change:

```sh
UPDATE_VECTORS=1 SBF_OUT_DIR=target/deploy cargo test --test v2_vectors
```

then copy the file across; the SDK spec fails until it follows.
