# Size Notes — `intent-factory` (pinocchio)

This document describes transaction-byte sizing for **this program only**:

- `execute` (`variant = 0`)
- `refund` (`variant = 1`)
- `execute_bridge` (`variant = 3`)
- `refund_foreign_bridge` (`variant = 4`)

Primary focus is `execute` because CPI routing makes it the tight path.

Solana v0 packet hard limit: **1232 bytes**.

---

## Constants that bound size

From `src/constants.rs`:

- `MAX_TRANSFER_NB = 8`
- `MAX_CPI_NB = 16`
- `MAX_ACC_PER_CPI = 128`
- `MAX_OVERRIDE_PER_CPI = 32`

---

## `execute` instruction bytes

### Exact `ix.data` layout

Instruction data is `variant(1)` + `rest`:

- `amount_in`: `8`
- `salt`: `32`
- `transfer_nb`: `1`
- `transfer_min_amounts`: `8 * transfer_nb`
- `cpi_count`: `1`
- for each CPI:
  - `acc_count`: `1`
  - `override_count`: `1`
  - overrides: `2 * override_count` (`pos`, `flags`)
  - `inner_data_len`: `2`
  - `inner_data`: `inner_data_len`

So:

`execute_ix_data_len = 43 + 8T + Σ(4 + 2Vj + Dj)`

where:

- `T = transfer_nb`
- `Vj = override_count` of CPI `j`
- `Dj = inner_data_len` of CPI `j`

Single-CPI form:

`execute_ix_data_len = 47 + 8T + 2V + D`

Typical baseline (`T=1`, `V=1`, one swap CPI):

`execute_ix_data_len = 57 + D`

Mainnet-validated (June 2026): across ~20 landed `execute` txs wrapping real
aggregator routes (2–12 CPIs, `T=1`), every measured data length matched this
formula exactly (observed range: `140–277` bytes).

### `execute` account-metas count

For one `execute` instruction:

`N_accounts = 4 + I_spl + T + Σ(acc_count_j)`

- header `4` = `executor`, `pda`, `refund`, `from_program`
- `I_spl = 1` for SPL (`pda_ata`), else `0` for SOL
- `T` transfer-check destination accounts
- each CPI contributes `acc_count_j` contiguous accounts (`0` index is inner callee program id)

### Swap-CPI budget framing

For one swap CPI (`j=1`) with:

- `K = acc_count_1` (swap program id + swap accounts)
- `V = override_count_1`
- `D = inner_data_len_1`

the `execute`-owned bytes that scale with swap routing are:

- account indices in outer `ix.accounts`: `+K`
- CPI wrapper fields in `ix.data`: `+(4 + 2V + D)`
- plus key-storage cost for any unique swap pubkeys not already present:
  - static key path: `~32` bytes per new key
  - lookup-table path: `~1` lookup index byte per key (+ ALT entry overhead)

Rule of thumb:

- without per-tx ALT for swap keys, each new swap key usually costs ~`33` tx bytes (`32` key + `1` account index)
- with per-tx ALT, each new swap key is usually ~`2` tx bytes (`1` lookup index + `1` account index), plus one-time ALT overhead

---

## `execute_bridge` instruction bytes

`execute_bridge` carries neither a salt — it is recomputed from the carrier's own bytes — nor the
deposit amount, so its data length is:

```text
execute_bridge_ix_data_len = 35 + Σ_j (4 + 2·V_j + D_j)
```

- `35` = variant(1) + flags(1) + nonce(8) + min_in_rate(8) + min_out_rate(16) + cpi_count(1)
- per CPI `j`: `acc_count(1) + override_count(1) + 2·V_j + inner_data_len(2) + D_j`

Compared with `execute` (`43 + 8T + …`), the fixed prefix is 16 bytes smaller at `T = 1` (35 against
51): the 8-byte amount, the 32-byte salt, `transfer_nb` and the `8T` bytes of minimums give way to
`flags`, an 8-byte nonce, an 8-byte input share and a 16-byte output rate.

Account count:

```text
N_accounts = 5 + Σ_j acc_count_j
```

The header is always five accounts (executor, pda, funder, from_program, pda_ata): variant 3 is SPL-only.
Custody is not a header slot — the program reads it from the carrier's own CPI slice, so it costs no extra
account index.

### Measured: lifiIntents

The captured sponsored route (`tests/fixtures/lifi_intents_open_sponsored.bin`), wrapped by
`execute_bridge` with LiFi's fee transfer as a second CPI, as the test suite builds it:

| | |
|---|---|
| `open` instruction data | 393 B, 12 accounts (callee + 11), two overrides: the sponsor and the PDA |
| Fee `TransferChecked` | 10 B, 5 accounts, one override: the PDA |
| `execute_bridge` ix data | 452 B = 35 + (4 + 2·2 + 393) + (4 + 2·1 + 10) |
| Compute units | 121,546 for the `open` alone under Mollusk (`execute_bridge_opens_a_lifi_intents_order`), 156 of them the refund-horizon bind and its clock read |

On mainnet, the first funded execution on the live program (`3dn2pp8D…`, slot 453852532, 6 USDC
Solana → Arbitrum), measured on the deployed build (`226225c6…`). This head changes no wire byte: it
removes checks that could not fire and adds the refund-horizon bind, which reads the clock through a
syscall rather than an account.

| | |
|---|---|
| **v0 transaction** | **1,051 B** — 181 B of headroom; one signature, 11 static keys and one lookup table loading 7 more |
| `execute_bridge` ix data | 491 B, five CPI blocks, 39 account metas |
| Compute units | 138,183 for the whole transaction |

---

## `refund` instruction bytes

### Exact `ix.data` layout

Instruction data is `variant(1)` +:

- `amount_in`: `8`
- `salt`: `32`
- `transfer_nb`: `1`
- repeated `transfer_nb` times:
  - `dest_pubkey`: `32`
  - `min_amount`: `8`

So:

`refund_ix_data_len = 42 + 40T`

where `T = transfer_nb`.

Typical baseline (`T=1`):

`refund_ix_data_len = 82`

### `refund` account-metas count

- SOL path: `4` accounts
  - `executor`, `pda`, `refund`, `from_program`
- SPL path: `10` accounts
  - SOL header `4` + `pda_ata`, `refund_ata`, `mint`, `system_program`, `associated_token_program`, `memo_program`

`refund` does not carry CPI route bytes, so sizing is much more stable.

---

## `refund_foreign_bridge` instruction bytes

The only instruction here with a **constant** size — no transfer section, no CPI section:

```text
refund_foreign_bridge_ix_data_len = 138
```

`variant(1) + flags(1) + nonce(8) + min_in_rate(8) + min_out_rate(16) + bound_mint(32) + terms(72)`, where
`terms` is `dest_chain_id(8) + recipient(32) + dest_token(32)`.

Against v1's `refund_foreign` at `74 + 40T`: 114 bytes at `T = 1`, 154 at `T = 2`. So v2 costs 24 bytes
more than a single-destination v1 refund and 16 less than a two-destination one, and never varies.

Account metas are identical to `refund` / `refund_foreign`:

```text
N_accounts = 4                     (SOL path: executor, pda, funder, system_program)
N_accounts = 10                    (SPL path: + pda_ata, funder_ata, mint,
                                     system_program, ata_program, memo_program)
```

Both paths are far inside the packet limit — a refund carries no route, so the envelope dominates.

---

## Tx-envelope bytes (independent of program logic)

For the common single-signer v0 flow with both compute-budget ixs:

- signatures shortvec + one signature: `65`
- v0 marker + message header: `4`
- recent blockhash: `32`
- shortvec headers for account keys / instructions / ALTs: usually `3`
- `SetComputeUnitLimit`: `8`
- `SetComputeUnitPrice`: `12`
- `ComputeBudget` program static key: `32`

Baseline envelope subtotal: about **156 bytes** before counting your program id, program accounts, lookup-table entries, and your instruction data.

---

## Worked baseline (execute, one swap CPI)

Assume:

- one signer (executor/fee payer)
- one transfer check destination (`T=1`)
- one CPI (`cpi_count=1`)
- one signer override for PDA (`V=1`)
- swap payload size `D`

Then:

- `execute_ix_data_len = 57 + D`
- account metas contributed by `execute`:
  - SPL: `6 + K` (`4` header + `pda_ata` + `dest` + CPI slice `K`)
  - SOL: `5 + K`

This is the shape to plug into your serializer/binary-search script when validating real routes against the `1232`-byte limit.

Observed on landed mainnet routes (June 2026): `cpi_count` 3–12,
`46–111` execute account metas, full v0 txs serializing to `780–1089` bytes
with 1–5 lookup tables — comfortably under the `1232` limit.

---

## Practical guidance

1. Always size with actual serialized v0 transactions (`VersionedTransaction.serialize()`).
2. For medium/large routes, assume a per-tx ALT for swap keys; no-ALT routes run out of bytes quickly.
3. Keep `transfer_nb` and `cpi_count` as low as possible; both increase account and/or data bytes.
4. `refund` is rarely the byte bottleneck; optimize `execute` first.

---

## Methodology

For production sizing, use binary search over swap payload bytes and account count with your exact account list + ALT layout, then assert serialized length `< 1232`.
