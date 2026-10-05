# intent-factory

Solana program for intent-constrained execution from a PDA vault.

It exposes five instructions:

- `execute` (`variant = 0`): run one or more CPIs, enforce transfer outcomes, then close/sweep the source vault.
- `refund` (`variant = 1`): return vault funds to the `refund` account and close the vault path.
- `refund_foreign` (`variant = 2`): recover an arbitrary asset owned by the intent PDA — native SOL or **any** SPL mint, including one not tied to the intent's bound mint (e.g. a wrong-mint deposit) — to the `refund` account. Authorized by the `refund` account **or** the `executor`.
- `execute_bridge` (`variant = 3`): execute a **cross-chain** intent. Decodes the carrier instruction it is about to run, rebuilds the delivery terms from those bytes, re-derives the deposit address from them, and asserts the carrier's own escrow received the funds.
- `refund_foreign_bridge` (`variant = 4`): recover any asset owned by a **cross-chain** intent PDA to the `funder`. The v2 counterpart of `refund_foreign`, and the only way funds leave a v2 vault other than a successful `execute_bridge`.

Built with `pinocchio` and tested with
[`mollusk-svm`](https://crates.io/crates/mollusk-svm).

For transaction-byte sizing of the instructions, see [`SIZE.md`](./SIZE.md).

---

## Audit and deployed program

Audited by [Pashov Audit Group](https://github.com/PashovAuditGroup/LiFi_IntentFactory_July26_MERGED/issues) — two Low-severity findings. **L-02** (refunds to memo-required Token-2022 accounts) was fixed and re-audited as closed.

**The audited worktree is exactly this branch.** The L-02 fix landed in #2, so `feat/add-intent-factory-program` compiles to the same bytes that were audited and deployed.

> **Post-audit change — `execute_bridge` (variant 3) and `refund_foreign_bridge` (variant 4).** The
> cross-chain instructions were added after the audit, so a build containing them no longer matches the
> hash below. It is **purely additive**: the
> audited instructions and every module they use are byte-for-byte unchanged, which
> `git diff` proves and two tests enforce in CI —
> `bridge::cpi_scan::tests::execute_rs_is_unchanged_since_the_audit` pins `execute.rs` by sha256, and
> `inner_account_meta_is_pinned_to_execute` pins the one function `execute_bridge` duplicates.
> (Note `cargo fmt` repo-wide *does* rewrite the audited files — this repo has never been
> rustfmt-clean — so format new files individually; the sha pin will fail if you forget.)
>
> Changes outside the new files: `pub mod` lines in `src/lib.rs` and `src/instructions/mod.rs`, two
> match arms in the dispatcher, error codes 19–34 appended to `src/errors.rs` (20–22 and 30–31 reserved since EXBE-615), and two Cargo entries.
> Variant 4 added no error codes at all — every refusal it makes was already named.

| | |
|---|---|
| Program id | `CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz` |
| Deployed slot | `440095082` |
| Binary | 107,408 bytes, sha256 `62fc710fedba17f7b115e1d2b399466d632c6226be1f7f8a989df68c0ef1320f` |

### Verify a build against the deployed program

```bash
cargo clean && cargo build-sbf
solana program dump CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz /tmp/onchain.so -u mainnet-beta
cmp target/deploy/intent_factory.so /tmp/onchain.so && echo "byte-for-byte identical"
```

Both files must be 107,408 bytes and hash to `62fc710f…1320f`.

Anchor on the **binary hash**, not commit SHAs: the fix was cherry-picked onto this branch, so commit ids differ from the branch it was audited on while the compiled bytes do not.

This check reproduces the *audited* build, i.e. a worktree without the cross-chain instructions. With
variants 3–4 the binary is **140,544 bytes** (sha256 `b3cf77b42e423537e0b902fdd31ab242d4f6019e67dabb19a3c83f047de0f5cb` for the current
source), 33,136 bytes larger than the deployed program — see [`DEPLOY.md`](./DEPLOY.md)
for the `solana program extend` step that upgrade requires.

---

## Program overview

### Instruction summary

| Variant | Instruction      | File                                 | Purpose                                                                                                        |
| ------- | ---------------- | ------------------------------------ | ------------------------------------------------------------------------------------------------------------- |
| `0`     | `execute`        | `src/instructions/execute.rs`        | Run CPI route, enforce `min` deltas, require source drained, cleanup vault.                                    |
| `1`     | `refund`         | `src/instructions/refund.rs`         | Re-derive same intent PDA and return the bound asset to the `refund` account.                                  |
| `2`     | `refund_foreign` | `src/instructions/refund_foreign.rs` | Re-derive the intent PDA from the bound-mint preimage and recover any asset the PDA owns (SOL or any SPL mint) to the `refund` account. |
| `3`     | `execute_bridge` | `src/instructions/execute_bridge.rs` | Run a cross-chain route: bind the carrier instruction's terms to the deposit address, enforce custody delta, require source drained, cleanup vault. |
| `4`     | `refund_foreign_bridge` | `src/instructions/refund_foreign_bridge.rs` | Re-derive a v2 intent PDA from the terms supplied in data and recover any asset the PDA owns (SOL or any SPL mint) to the `funder`. |

The variant byte is the first byte of instruction data; `src/lib.rs` dispatches on it.

Variants `0`–`2` share the v1 (`isv1`) intent commitment; variants `3`–`4` use the v2 (`isv2`)
cross-chain commitment described below. The domains are separate, so a v1 and a v2 intent can never
address the same PDA — which is also why a v2 intent is recoverable **only** by variant `4`, and why
that instruction is a prerequisite for putting funds through variant `3` rather than a follow-up.

### Shared intent/PDA model

Variants `0`–`2` bind to the same v1 intent hash (see `src/intent_hash.rs`):

- PDA seeds: `[INTENT_PDA_SEED, intent_hash]`
- `INTENT_PDA_SEED = b"intent"`
- preimage domain separator: `b"isv1"`

Hashed fields:

- `refund`
- `mint` — the intent's bound mint (`SystemProgram` for SOL, or `ta.mint` from the canonical source ATA for SPL). `execute` / `refund` read it from the source ATA; `refund_foreign` takes it from instruction data, which is what lets it recover assets other than the bound mint.
- `amount_in`
- `salt`
- `executor`
- `transfer_nb`
- `transfer_destinations[]`
- `transfer_min_amounts[]`

CPI payload bytes are **not** hashed.

Two properties of the model worth calling out explicitly:

- **`amount_in` is not verified on-chain.** It is part of the preimage (so it
  contributes to PDA uniqueness) but the program never checks that the vault
  actually holds `amount_in`. An underfunded intent is still executable as long
  as the min-delta checks are met. Funding correctness is the caller's
  responsibility.
- **Replay protection is economic, not stateful.** There is no "consumed"
  marker on the PDA. Re-running `execute` on an already-drained intent, or
  `refund` on an already-reaped PDA, succeeds as a no-op (source is already
  `0`). Because a meaningful intent sets nonzero mins, a second `execute`
  cannot deliver anything. Do **not** create zero-min intents: they guarantee
  nothing and a zero-min `execute` is a trivially satisfiable no-op.

---

## `execute` (`variant = 0`)

### High-level flow

1. Parse data prefix (`amount_in`, `salt`, `transfer_nb`, `mins[]`, `cpi_count`).
2. Parse account header and source type (SOL or SPL ATA source).
3. Rebuild intent hash and verify PDA.
4. Snapshot transfer-check destination balances.
5. Execute `cpi_count` CPIs via `invoke_signed`.
6. Enforce postconditions:
   - source drained (`SOL`: PDA lamports `0`, `SPL`: source ATA amount `0`)
   - each destination delta `>= min[i]`
7. Cleanup:
   - `SPL`: close source ATA to executor
   - `SOL`: any PDA residual lamports are swept (in step 6b, before the drain
     check) to the System-owned destination with the largest inflow during the
     route; the PDA must then hold exactly `0`

Postcondition caveat: see [Known limitation: dust griefing on `execute`](#known-limitation-dust-griefing-on-execute).

### `execute` instruction data layout (`rest` after variant byte)

| Offset | Size              | Field                    | Notes                      |
| ------ | ----------------- | ------------------------ | -------------------------- |
| `0`    | `8`               | `amount_in`              | `u64` LE                   |
| `8`    | `32`              | `salt`                   | bytes                      |
| `40`   | `1`               | `transfer_nb`            | `1..=8`                    |
| `41`   | `8 * transfer_nb` | `transfer_min_amounts[]` | `u64` LE each              |
| next   | `1`               | `cpi_count`              | `1..=16`                   |
| next   | variable          | CPI blocks               | repeated `cpi_count` times |

No destination pubkeys in `execute` data; transfer-check destinations are in accounts.

#### One CPI block

| Field            | Size                 | Notes                                                        |
| ---------------- | -------------------- | ------------------------------------------------------------ |
| `acc_count`      | `1`                  | `1..=128`; CPI slice length (`0` index is callee program id) |
| `override_count` | `1`                  | `0..=32`                                                     |
| overrides        | `2 * override_count` | repeated `(pos, flags)`                                      |
| `inner_data_len` | `2`                  | `u16` LE                                                     |
| `inner_data`     | `inner_data_len`     | opaque bytes for callee                                      |

Override `flags` bits: `bit0 = writable` (`FLAG_INNER_WRITABLE = 1`), `bit1 = signer` (`FLAG_INNER_SIGNER = 2`).

Override semantics (both harmless, but explicit): overrides are applied in
order, so if the same `pos` appears more than once the **last** entry wins; an
override whose `pos` is `0` targets the callee program id slot and has no
effect (the program id is never passed as an inner account meta). Positions
`>= acc_count` are rejected with `InvalidCpiAccountSpec`.

Trailing bytes after last CPI block are rejected (`InvalidInstructionData`).

### `execute` accounts

Header:

1. `executor` (signer, writable)
2. `pda` (writable vault)
3. `refund` (readonly)
4. `from_program` (`SystemProgram` or `spl_token` / `spl_token_2022`)

SPL-only:

5. `pda_ata` (writable source ATA; the program reads `ta.mint` from its unpacked `TokenAccount` rather than taking a separate mint account)

Then, in order:

6. transfer-check destinations (`transfer_nb` accounts, writable, pairwise
   distinct — duplicates are rejected with `DuplicateTransferDestination`)
7. CPI slices — for each CPI: callee program id followed by its inner accounts

### CPI safety model

- No CPI to this program (`CpiToSelfNotAllowed`).
- Denylist blocks all BPF loaders — legacy (v1/v2), upgradeable (v3), and
  loader-v4 (`CpiProgramDenied`).
- Inner signer override allowed only for `executor` or `pda` (`InnerSignerNotAllowed`).
- Writable escalation above outer metas is forbidden (`WritableEscalationNotAllowed`).

A CPI _allowlist_ is intentionally not used: routes go through arbitrary DEXes
and prop AMMs, of which there are many and new ones appear regularly, so a
fixed allowlist is not maintainable. Safety comes from the outcome
postconditions (min deltas, source drained) rather than from restricting which
programs the route may call.

---

## `refund` (`variant = 1`)

### High-level flow

1. Parse full intent preimage from data (`amount_in`, `salt`, `transfer_nb`, dest+min pairs).
2. Parse account header and source type (SOL or SPL ATA source).
3. Rebuild intent hash and verify PDA.
4. Return funds:
   - `SOL`: close/sweep PDA to `refund`
   - `SPL`: ensure canonical `refund_ata`, create idempotently if needed, transfer full source ATA balance to `refund_ata` (on Token-2022, a Memo CPI is emitted immediately before the transfer so memo-required destination ATAs stay refundable)
5. Cleanup:
   - `SPL`: close source ATA (rent recipient = `executor`)

### `refund` instruction data layout (`rest` after variant byte)

| Offset | Size     | Field                       | Notes                      |
| ------ | -------- | --------------------------- | -------------------------- |
| `0`    | `8`      | `amount_in`                 | `u64` LE                   |
| `8`    | `32`     | `salt`                      | bytes                      |
| `40`   | `1`      | `transfer_nb`               | `1..=8`                    |
| `41`   | repeated | `(dest_pubkey, min_amount)` | each pair = `32 + 8` bytes |

Exact-length parsing: trailing bytes are rejected (`InvalidInstructionData`).

### `refund` accounts

Header:

1. `executor` (signer)
2. `pda` (writable)
3. `refund` (SOL path writable; SPL path readonly owner of destination ATA)
4. `from_program` (`SystemProgram` or `spl_token` / `spl_token_2022`)

SPL-only tail:

5. `pda_ata` (writable source ATA)
6. `refund_ata` (writable destination ATA)
7. `mint` (readonly)
8. `system_program` (readonly, ATA create CPI)
9. `associated_token_program` (readonly)
10. `memo_program` (readonly, SPL Memo program v2 `MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr`)

---

## `refund_foreign` (`variant = 2`)

Recovers an arbitrary asset owned by the intent PDA to the hash-bound `refund`
account. Unlike `refund`, the recovered asset is decoupled from the intent's
bound mint: the bound mint travels in the instruction data (it identifies and
authorizes the PDA), while the recovered asset is whatever the supplied
`from_program` and source account point at. This makes recoverable:

- a **foreign SPL mint** deposited into `ATA(pda, other_mint)` (a wrong-mint
  deposit), which `refund` cannot reach because it re-derives the PDA from the
  source ATA's own mint;
- **native SOL** stranded on the PDA of an SPL intent (which `refund`'s SPL path
  never sweeps);
- the intent's **bound** asset as well (SOL or SPL) — no special-casing.

### Authorization

The transaction must be signed by the `refund` account **or** the `executor`
(either suffices). Funds can only ever land at the hash-bound `refund` account
(SOL sweep) or its canonical ATA (SPL), so the signer chooses *who may trigger*
recovery, not where funds go — a signing executor cannot redirect them. See the
executor trust-model limitations below.

### High-level flow

1. Parse the full intent preimage from data, including the 32-byte `bound_mint`.
2. Parse the account header and source type (SOL or SPL ATA source); for SPL, the
   recovered mint is read from the source ATA (independent of `bound_mint`).
3. Rebuild the intent hash using `bound_mint` and verify the PDA.
4. Recover funds:
   - `SOL` (`from_program = System`): sweep all PDA lamports to `refund`.
   - `SPL`: ensure the canonical `refund_ata`, transfer the full source ATA
     balance, then close the source ATA (rent recipient = whichever eligible
     account signed, preferring `refund`).

The SOL sweep and SPL transfer/close reuse the same helpers as `refund`, so
rent handling is identical; the only differences are the data-supplied bound
mint and the `refund`-or-`executor` signer.

### `refund_foreign` instruction data layout (`rest` after variant byte)

| Offset | Size     | Field                       | Notes                                                   |
| ------ | -------- | --------------------------- | ------------------------------------------------------- |
| `0`    | `8`      | `amount_in`                 | `u64` LE                                                |
| `8`    | `32`     | `salt`                      | bytes                                                   |
| `40`   | `32`     | `bound_mint`                | intent's bound mint (`SystemProgram` for a SOL intent)  |
| `72`   | `1`      | `transfer_nb`               | `1..=8`                                                 |
| `73`   | repeated | `(dest_pubkey, min_amount)` | each pair = `32 + 8` bytes                              |

Exact-length parsing: trailing bytes are rejected (`InvalidInstructionData`).
This is the `refund` layout with a 32-byte `bound_mint` inserted after `salt`.

### `refund_foreign` accounts

Header (both paths):

1. `executor` (address bound into the hash; signer if it is the trigger)
2. `pda` (writable)
3. `refund` (recovery destination; signer if it is the trigger)
4. `from_program` (`SystemProgram`, or `spl_token` / `spl_token_2022`)

SPL-only tail (same order as `refund`):

5. `pda_ata` (writable source ATA for the recovered mint)
6. `refund_ata` (writable destination ATA for the recovered mint)
7. `mint` (readonly, the recovered mint)
8. `system_program` (readonly, ATA create CPI)
9. `associated_token_program` (readonly)
10. `memo_program` (readonly, SPL Memo program v2 `MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr`)

Whichever of `refund` / `executor` signs and pays the SPL rent must be writable
(`SignerNotWritable` otherwise).

---

## `execute_bridge` (`variant = 3`)

Executes a **cross-chain** intent: one whose value leaves Solana through a carrier and is delivered
on another chain.

`execute` proves delivery with a balance delta on this chain. A cross-chain intent cannot — the
destination is somewhere else entirely. So `execute_bridge` inverts where the terms come from. The
caller does **not** supply the salt. The program decodes the carrier instruction it is about to run,
rebuilds the delivery terms from those bytes, and derives the deposit address from them. If the route
in front of the program would deliver to a different chain, recipient or token than the depositor was
promised, the derived address is not the account holding the funds and execution fails `InvalidPda`.

Two independent assertions:

- **Terms (what was promised).** The committed terms are folded into the `salt`, so verification *is*
  the PDA derivation — there is no separate comparison that could be skipped.
- **Custody (what happened).** The account the carrier credits is re-derived from the same bytes, and
  the balance-delta machinery from `execute` asserts the funds landed there, in exactly the amount
  the carrier instruction declared.
- **Floors (how much).** `min_in_rate` bounds the share of the vault the carrier must take here;
  `min_out_rate` bounds what it must promise per unit taken there. Both are committed in the hash as
  fixed-point rates and compared by inequality against the carrier's own instruction, in proportion to
  what the vault actually holds.

### Commitment (v2)

```text
terms = dest_chain_id(LE, 8) ‖ recipient(32) ‖ dest_token(32)                    // 72 bytes
salt  = sha256("isv2-salt" ‖ funder ‖ terms [‖ nonce(LE, 8)])                    // nonce omitted when perpetual
hash  = sha256("isv2" ‖ funder ‖ mint ‖ salt ‖ executor
               ‖ 0x01 ‖ CUSTODY_SLOT ‖ min_in_rate(LE) ‖ min_out_rate(LE, 16))   // 189 bytes
PDA   = find_program_address([INTENT_PDA_SEED, hash], program_id)
```

The hash keeps v1's field order with `transfer_nb` pinned to `1`; `CUSTODY_SLOT` is the program id, a
constant standing in for the destination v1 would have named. Terms are **normalized user intent
only** — destination chain, recipient, token. Carrier-internal pins (oracles, settlers, provers) are
deliberately excluded from the hash: hashing them would make the deposit address carrier-specific,
which would pin a bundle to one carrier at mint time. They are not unchecked — the settler uses them
without validating them, so each carrier's decoder pins them as code constants (EXBE-607).

The deposit amount is not a commitment field (EXBE-615 stage 2): two deposits by the same funder with
identical terms, nonce and rates share an address, and uniqueness rests on the nonce. The address
carries no amount at all — both floors are rates of whatever the vault holds at execution.

Non-Solana addresses are right-aligned in their 32-byte word (an EVM address is 12 zero bytes then 20
significant ones).

The two floors are hash fields, not salt fields, on purpose. The salt is rebuilt from the carrier's
decoded values, so it can only express equality; a floor is an inequality. Both travel in instruction
data, enter the hash from there, and the policy compares the carrier's own words against them —
**in proportion to the deposit**. They are fixed-point rates over `S = 1e18` (`src/bridge/ratio.rs`):

```text
min_in_rate  (u64)  = floor(quote_time_post_fee_quote_amount · S / quote_time_source_amount)
min_out_rate (u128) = floor(destinationAmountMin · S / quote_time_post_fee_quote_amount)

D = balance of ATA(pda, mint) at step 3, before any CPI
input.amount > 0
input.amount      · S ≥ D            · min_in_rate      // the carrier takes at least its share of the vault
outputs[0].amount · S ≥ input.amount · min_out_rate     // and promises at least the rate per unit taken
```

Nothing divides on-chain: each rule is the ratio inequality multiplied through, so the only rounding
is the mint-time floor, which costs at most `X / S` raw units at execution — zero for every amount
below `1e18` raw, i.e. every nine-decimal Solana deposit. At the reference deposit the two rules are
exactly the quote-time amounts; above it they scale, so a depositor who funds more than the quote was
drawn for buys a proportionally larger pull and a proportionally larger promise rather than a larger
surplus for the executor to route. `min_out_rate` is a u128 because 18-decimal destination amounts per
6-decimal input unit exceed u64; it fits while `destinationAmountMin / post_fee ≤ 3.4e20`, which the
backend refuses to mint beyond. A zero rate is "no floor". A route that promises more than the rate
executes; the surplus is the depositor's.

### Instruction data

```text
flags u8 | nonce u64 | min_in_rate u64 | min_out_rate u128 | cpi_count u8 | CPI blocks…
```

- `flags` bit 0 = perpetual (the salt then hashes no nonce, and `nonce` must be `0`). Any other bit is
  refused.
- The CPI blocks are framed exactly as `execute`'s.

Fixed prefix after the variant byte: **34 bytes** (`execute`'s is 41: the 32-byte salt and the 8-byte
amount are replaced by an 8-byte nonce, an 8-byte input share and a 16-byte output rate). Every term
comes from the carrier's bytes; the wire carries no hints and no amount.

### Accounts

```text
0 executor        signer
1 pda             writable   the intent vault
2 funder          readonly   hashed as the depositor identity
3 from_program    readonly   SPL Token / Token-2022
4 pda_ata         writable   the intent's source ATA
5.. CPI slices               each: callee program id, then its accounts
```

Custody has no header slot. It is the carrier's own account inside its CPI slice (lifiIntents: inner
account 6), which the decoder re-derives from the carrier bytes and the program snapshots directly — one
fewer account index on the wire, and nothing for a caller to point elsewhere.

Variant 3 is SPL-only: a System `from_program` is refused `WrongTokenProgram` at step 3, before the CPI
section is read. Native SOL on a v2 vault is never executed and is recoverable through
`refund_foreign_bridge`'s SOL path; bridging SOL means committing to wSOL.

### Flow

Ordered so every refusal happens before value moves: parse prefix → account header → source path →
**scan the whole CPI section without invoking** (framing, self-CPI, denylist, exact
consumption, exactly one registered carrier) → decode the carrier instruction into `CarrierFacts` →
bind them (`policy::bind`: mint, floors, slots, custody) → recompute salt and hash from the decoded terms →
verify PDA → pre-snapshot the custody slot the bind proved →
invoke every CPI → drain and delta checks, plus `delta == declared amount` → close the source ATA.

On a PDA mismatch the program emits the recomputed salt and hash via `sol_log_data` — the only
diagnostic it logs, because `InvalidPda` alone cannot tell an operator *which* term diverged.

### Carrier registry

A carrier decoder implements `src/bridge/facts.rs::CarrierDecoder`: one `decode` that returns
`CarrierFacts` — the normalized delivery terms, input token and amount, promised output, the slots of
its own account list the policy binds, the custody account re-derived from its bytes, and its refund
and time words — plus `SETTLEMENT`. The decoder owns shape only; every
comparison with the intent lives in `src/bridge/policy.rs::bind` and runs identically for every
carrier, so a second carrier is one decoder module and one registry line
(`src/bridge/carriers/mod.rs`). The decoder is selected by the program id of the single registered
carrier CPI in the batch — the commitment names no carrier, so a bundle may route through any
admitted carrier at solve time.

| Carrier | Program | Instruction | Binds |
| --- | --- | --- | --- |
| `lifiIntents` | `LiFiRp8RM7nJUZyUYC9FPPpDr7sAy5XPfBN6ABzBgT7` | `open` (`e4dc9b47c7bd3c2d`) | chain, recipient, token, floor, refund, deadlines |

**lifiIntents** (`src/bridge/carriers/lifi_intents.rs`). The Borsh `StandardOrder` argument *is* the intent, so
every term comes from the bytes and no external evidence is needed. Custody is
`ATA(PDA(["order_context", keccak256(borsh(order))]), mint)`, recomputed here rather than trusted.

Refused by the decoder: `outputs.len != 1`, a non-empty `callback_data`, an output word that does not
fit u128, `origin_chain_id != 1151111081099710`, and an order whose `user` or `order_context`
contradicts its own account list. Bound by the policy: `input.token == mint`,
`input.amount > 0`, `input.amount · S >= vault_balance · min_in_rate`,
`outputs[0].amount · S >= input.amount · min_out_rate` (`S = 1e18`, see `ratio.rs`), the
sponsor / user / source-ATA / mint / token-program slots against the executor, PDA and mint, the
custody slot against the derived escrow ATA, and the refund recipient (`user`) against the PDA. The
deadlines are the settler's: `fill_deadline` and `expires` are decoded and reported, never compared
on-chain (EXBE-615). The trust roots are pinned in the arm (EXBE-607): `input_oracle` must equal
`INPUT_ORACLE` (`49zLKETMq34…`, the Polymer oracle's state account on Solana), `outputs[0].oracle` and
`outputs[0].settler` the production `OUTPUT_ORACLE` / `OUTPUT_SETTLER` words, and `outputs[0].context`
must be empty or the 37-byte `0xe0` exclusive-filler shape. They stay out of the *commitment* for the
reason above, but the settler does not validate them — it only checks them for consistency with the
attestation, and the intents protocol accepts any signer as attestator — so the pin is the program's.
The solver pins the same words off-chain; a LiFi rotation of any of them is an in-place program upgrade
(the deposit address is unaffected, so funded deposits stay executable).

Layout verified byte-for-byte against a live mainnet `open` (slot 447542629) and a live sponsored
PDA-source route; both captures are committed under `tests/fixtures/` (see its README). The
`execute_bridge` suite runs the carrier's **real** mainnet ELF, so a layout change upstream fails the
tests rather than a funded bundle. `scripts/dump-settler.sh` re-checks the deployed bytes against the
committed fixture — the settler is upgradeable.

Measured on the captured route (2026-09-23, after EXBE-615): **115,805 CU** for the wrapped `open`
under Mollusk (the bare `open` costs 51,609 CU on mainnet), and a **1,115-byte** v0 transaction with no
lookup table, 117 B of headroom.

### CPI safety

Identical to `execute`'s model — same denylist, same self-CPI refusal, same inner-signer and
writable-escalation rules, from a copy of `inner_account_meta` pinned to the audited original by
`bridge::cpi_scan`'s tests. Two additions: exactly one CPI may target a registered carrier (zero or
two is a refusal), and every structural check runs before the first `invoke_signed` rather than
between invocations.

---

## `refund_foreign_bridge` (`variant = 4`)

Recovers assets from a **cross-chain** (v2) intent PDA to the `funder`.

This is the only way funds ever leave a v2 vault other than a successful
`execute_bridge`. The two commitments are domain-separated, so variants `1` and `2` cannot derive a v2
address at all: without this instruction, a cross-chain deposit that is never executed is stranded
permanently. Two cases it exists for:

- the bundle was funded but never solved — quote expired, no route, carrier de-registered;
- the carrier refunded the order back to the PDA **after** `execute_bridge` already ran and closed the
  source ATA. A carrier whose refund keeper recreates the user's token account (lifiIntents prepends an
  idempotent ATA create) puts the tokens somewhere only a foreign-asset recovery can reach.

Like v1's foreign variant it takes the bound mint from instruction data rather than reading it off the
source ATA, so it recovers the bound asset *and* anything else the PDA holds. There is deliberately no
plain v2 `refund`: this is a strict superset of one.

### Why the terms are on the wire here

`execute_bridge` refuses to take the delivery terms from its caller, because that caller is proposing a
route and could assert a delivery it is not performing. A refund performs **no delivery**, so there is
nothing to misstate. Every field in the payload is a pure commitment input — it selects no account, no
amount and no destination, it only addresses the vault. Wrong values derive a different PDA and fail
`InvalidPda` with the funds untouched, which is the same argument v1 already makes for `bound_mint`
travelling in data: the caller supplies a preimage field and is checked **by derivation, not by
comparison**.

That argument holds only while those fields feed nothing but the commitment. `min_in_rate` and
`min_out_rate` in particular are never enforced here — there is no delivery to measure them against. The
`funds_are_untouched_when_the_terms_are_wrong` test pins it.

### Authorization

Signed by the `funder` **or** the `executor` (either suffices), exactly as `refund_foreign`. Funds can
only ever land at the hash-bound `funder` (SOL sweep) or its canonical ATA (SPL), so the signer chooses
*who may trigger* recovery, not where funds go — a signing executor cannot redirect them.

### `refund_foreign_bridge` instruction data layout

Fixed at 137 bytes after the variant byte; parsed exact-length.

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 1 | `flags` (bit 0 = perpetual) |
| 1 | 8 | `nonce` u64 LE (must be `0` when perpetual) |
| 9 | 8 | `min_in_rate` u64 LE — commitment input only |
| 17 | 16 | `min_out_rate` u128 LE — commitment input only |
| 33 | 32 | `bound_mint` |
| 65 | 8 | `terms.dest_chain_id` u64 LE |
| 73 | 32 | `terms.recipient` |
| 105 | 32 | `terms.dest_token` |

Bytes `0..33` are byte-identical to `execute_bridge`'s head, and both parsers read it through one
`read_v2_head`, so the two can never disagree about what a flag byte means.

### `refund_foreign_bridge` accounts

| # | Account | Notes |
| --- | --- | --- |
| 1 | `executor` | address bound into the hash; signer if it is the trigger |
| 2 | `pda` | writable, the intent vault |
| 3 | `funder` | **writable**; recovery destination; signer if it is the trigger |
| 4 | `from_program` | System / SPL Token / SPL Token-2022 |

SPL path only, indices 5–10: `pda_ata`, `funder_ata`, `mint`, `system_program`,
`associated_token_program`, `memo_program`.

Whichever of `funder` / `executor` signs and pays the SPL rent must be writable (`SignerNotWritable`
otherwise); the payer is preferred in that order.

> **`funder` is writable here and readonly in variant `3`.** In `execute_bridge` it is a passive
> identity hashed as the depositor; here it is also the recovery destination and an eligible signer.
> Account privileges are per-instruction, so a client must not reuse one meta list across the two.

### High-level flow

Numbered to match `refund_foreign`, whose blocks 2, 3 and 5 this reuses verbatim:

1. Parse the fixed 137-byte payload.
2. Account header; require `funder` or `executor` to sign.
3. Resolve the source path and read the **recovered** mint off the source ATA (independent of
   `bound_mint`).
4. Rebuild the v2 commitment — terms → salt → hash → PDA — and require it to equal the `pda` account.
   On a mismatch the recomputed salt and hash are logged via `sol_log_data`, as in variant `3`.
5. Recover to the `funder` and close the vault path: SOL sweep, or ATA create → (Token-2022 memo) →
   `TransferChecked` → close.

Note that the SPL path does issue CPIs — the memo one is the L-02 audit fix — but unlike variant `3`
there is no *caller-supplied* CPI section, no carrier and no decoder. A v2 intent therefore stays
refundable even after a carrier is de-registered from the program.

---

## Errors

Custom errors (`ProgramError::Custom(N)`):

| `N`  | Variant                        | Meaning                                                                   |
| ---- | ------------------------------ | ------------------------------------------------------------------------- |
| `0`  | `InvalidPda`                   | Derived PDA mismatch                                                      |
| `1`  | `MinAmountNotMet`              | `execute`: destination delta below min (not raised by `execute_bridge`, whose floor is proportional and proven on the carrier bytes in `bind`) |
| `2`  | `WrongTokenProgram`            | `from_program` is not SPL Token / Token-2022 (`execute_bridge`), or not System / SPL Token / Token-2022 (`execute`, `refund`, `refund_foreign`, `refund_foreign_bridge`) |
| `3`  | `InvalidTransferNb`            | `transfer_nb == 0` or `> 8`                                               |
| `4`  | `InsufficientData`             | Truncated instruction data                                                |
| `5`  | `NotEnoughAccounts`            | Account list too short                                                    |
| `6`  | `FromAtaNotEmpty`              | `execute` / `execute_bridge`: SPL source ATA not fully drained after CPIs |
| `7`  | `AtaDerivationFailed`          | Associated token address derivation failed                                |
| `8`  | `InvalidCpiCount`              | `execute`: `cpi_count == 0` or `> 16`                                     |
| `9`  | `InvalidCpiAccountSpec`        | `execute`: invalid CPI `acc_count` / `override_count` / override position |
| `10` | `CpiToSelfNotAllowed`          | `execute`: inner CPI targets this program                                 |
| `11` | `CpiProgramDenied`             | `execute`: inner CPI target is on denylist                                |
| `12` | `InnerSignerNotAllowed`        | `execute`: unauthorized inner signer escalation                           |
| `13` | `WritableEscalationNotAllowed` | `execute`: unauthorized writable escalation                               |
| `14` | `SolSourcePdaNotDrained`       | `execute` (after the sweep) / `execute_bridge` (no sweep): PDA lamports after CPIs not `0` |
| `15` | `InvalidSourceAta`             | SPL source ATA is not canonical/valid for `(pda, mint, token_program)`    |
| `16` | `InvalidDestinationAta`        | `refund` / `refund_foreign` / `refund_foreign_bridge`: destination ATA/mint mismatch for the hash-bound recovery account |
| `17` | `DuplicateTransferDestination` | `execute`: the same destination appears twice in the transfer-check list  |
| `18` | `SignerNotWritable`            | `refund_foreign` / `refund_foreign_bridge`: the eligible signer selected as SPL rent payer is not writable |
| `19` | `InvalidBridgeFlags`           | `execute_bridge` / `refund_foreign_bridge`: unknown `flags` bit, or perpetual intent with a non-zero nonce |
| `20` | `InvalidHintMask`              | reserved: hint machinery removed (EXBE-615 stage 2); unreachable, never reassigned |
| `21` | `HintNotAllowed`               | reserved: see 20                                                          |
| `22` | `MissingTermHint`              | reserved: see 20                                                          |
| `23` | `NoCarrierCpi`                 | `execute_bridge`: no CPI targets a registered carrier                     |
| `24` | `MultipleCarrierCpis`          | `execute_bridge`: more than one CPI targets a registered carrier          |
| `25` | `UnknownCarrierInstruction`    | `execute_bridge`: carrier data too short, or an undecoded discriminator   |
| `26` | `MalformedCarrierData`         | `execute_bridge`: carrier payload does not match the decoded layout       |
| `27` | `CarrierDataMismatch`          | `execute_bridge`: decoded field contradicts the intent (source/mint/origin) or a pinned trust root (oracle/settler) |
| `28` | `CarrierAccountMismatch`       | `execute_bridge`: a carrier CPI account slot is not the required account  |
| `29` | `BridgeAmountBelowMin`         | `execute_bridge`: the carrier takes less than the committed share of the vault balance (`min_in_rate`), or nothing |
| `30` | `BridgeDeadlineExpired`        | reserved: deadline check removed (EXBE-615); unreachable, never reassigned |
| `31` | `BridgeDeadlineOrder`          | reserved: deadline check removed (EXBE-615); unreachable, never reassigned |
| `32` | `CustodyAccountMismatch`       | `execute_bridge`: the carrier's custody account is not the one derived from the route |
| `33` | `CustodyDeltaMismatch`         | `execute_bridge`: custody received a different amount than declared       |
| `34` | `BridgeOutputBelowMin`         | `execute_bridge`: the carrier promises less destination output per unit taken than the committed rate (`min_out_rate`) |

Non-custom Solana errors used:

- `ProgramError::MissingRequiredSignature` (`execute` / `refund`: executor must sign; `refund_foreign`: the `refund` account or the `executor` must sign)
- `ProgramError::InvalidInstructionData` (invalid variant, trailing bytes, malformed fixed layout)
- `ProgramError::IncorrectProgramId` (`refund` / `refund_foreign`: supplied associated-token-program account is not the ATA program)

---

## Known limitation: dust griefing on `execute` and `execute_bridge`

`execute` is fail-closed on strict source-drain checks:

- SOL source: PDA lamports must end at exactly `0`.
- SPL source: source ATA token amount must end at exactly `0`.

`execute_bridge` applies both invariants on its only (SPL) path and has no sweep step: dust on the PDA
fails the execution and is recovered through `refund_foreign_bridge`'s SOL path.

Because PDA/ATA addresses are deterministic and public, third parties can send dust to the source before `execute`, causing otherwise-valid execution to fail these invariants.

This is a liveness/griefing tradeoff, not a direct fund-loss vector. Funds remain recoverable through `refund`:

- SOL refund sweeps full current PDA lamports to the `refund` account.
- SPL refund transfers full current source ATA token balance to `refund_ata` (source ATA close rent follows configured recipient policy).

---

## Executor trust model: surplus and output asset

The executor is a **trusted party** in this model — the same trust already
required for liveness (see the refund limitation below). The outcome checks
verify the route's results; three aspects of those results are, by design,
determined by the executor:

- **Surplus goes to the executor.** `execute` guarantees that each
  destination receives at least its `min` amount and that the source is fully
  drained. Anything in the vault beyond what the route needs to satisfy the
  mins is the executor's margin: SPL surplus is routed wherever the executor's
  CPIs send it, and residual SOL is swept to whichever System-owned
  destination received the most during the route. The program never returns
  surplus to the `refund` account on `execute`.
- **The output asset is chosen by the route.** The intent hash binds
  destination addresses and min amounts, but **not the asset** each
  destination receives. The min-delta check measures whatever unit the
  destination account holds after the route: token amount if it is a token
  account, lamports if it is System-owned. For a destination ATA that does not
  exist yet at execution time, the route determines which of the two the
  account becomes. To pin the output asset on-chain, pre-create the
  destination token account.
- **Vault rent goes to the executor.** When the incoming asset is an SPL
  token, the source ATA is closed at the end of `execute` (and of `refund`)
  and its rent lamports are sent to the executor. When the incoming asset is
  SOL, the lamports that kept the intent PDA rent-exempt are part of the vault
  balance, so on `execute` they follow the surplus rules above and accrue to
  the executor.

Guidance for intent creators: fund the vault with exactly `amount_in`, set
mins that reflect the full expected output, and pre-create destination token
accounts when the output asset should be fixed independently of the route.

In the broader intent system (of which this on-chain contract is just one
part), the executor is operated by the protocol itself: swaps are quoted from
the token amount actually held in the intent PDA, and the output min-amount
check is derived from the input amount declared by the user.

---

## Known limitation: `refund` requires the executor; `refund_foreign` does not

`refund` (`variant = 1`) requires the `executor` as signer (a different signer
changes the hash, so PDA verification fails). Taken alone, a lost executor key —
or an executor that never submits — leaves the bound asset unrecoverable *via
`refund`*.

`refund_foreign` (`variant = 2`) relaxes this: it accepts the `refund` account
**or** the `executor` as signer, and recovers **both** the bound asset and any
other asset the PDA owns (native SOL or any SPL mint). So an intent whose
`refund` account can sign is recoverable by the refund party alone, without the
executor — for SPL and SOL intents alike. Funds can only ever land at the
hash-bound `refund` account regardless of who signs, so this widened signer set
is a liveness/authorization change, not a fund-safety one.

Two consequences, by design:

- The refund party can now unilaterally reclaim the bound asset of a live
  intent — i.e. cancel it — and this can race the executor's `execute`. This is
  a liveness race, not a fund-loss vector (the destination is hash-bound).
- If the `refund` account itself cannot produce a signature (e.g. it is a
  program/PDA with no signing path) **and** the executor is also unavailable,
  funds remain unrecoverable. Both eligible signers being unavailable is the only
  remaining stuck case.

The executor remains a trusted liveness party for `execute`. Intent creators
should fund intents whose executor they trust, and prefer a `refund` account
they control.

---

### The v2 analogue

A cross-chain (v2) intent has no executor-only refund at all: `refund_foreign_bridge` is its single
recovery path, and it accepts either eligible signer. v2 is therefore strictly *more* available than v1
— the lost-executor-key case that strands a v1 bound asset does not arise — with the same cancel-race
caveat, since the funder can trigger recovery on a live intent and race its own `execute_bridge`. Funds
go to the funder either way, so that is a liveness race, not a fund-loss vector.

---

## Known limitation: mint-level risks (SPL Token and Token-2022)

The transfer funding an intent (SOL to the PDA, or SPL to the PDA's ATA)
happens **before** any instruction of this program runs, so the program cannot
screen the mint at deposit time. Mint risk must be assessed **off-chain,
before funding**.

Applies to **both** SPL Token and Token-2022 mints:

- **Freeze authority** — a mint with an external freeze authority can have the
  vault ATA frozen at any time, permanently blocking `execute`, `refund`, and
  `refund_foreign`.

Token-2022 extensions only:

- **`MemoTransfer`** — destination ATAs that require incoming memos are
  supported: both refund paths emit a Memo CPI immediately before the
  `TransferChecked` (the extension only accepts a memo that is the transfer's
  immediately preceding sibling CPI, so a transaction-level memo can never
  satisfy it).
- **`TransferFeeConfig`** — fee mints are supported, but integrators must
  account for the fee when setting mins and when reconciling refunded
  balances.
- **`TransferHook`** — transfer-hook mints require extra accounts that neither
  `refund`, `refund_foreign`, nor the token-move helper forwards, so the
  `TransferChecked` CPI reverts. For such mints both `refund` and `refund_foreign`
  always revert; recovery is only possible through a cooperative `execute` route
  in which the executor supplies the hook's extra accounts as part of its own CPI.
- **`PermanentDelegate`** — the delegate can seize the vault ATA balance at any
  time, before `execute` or `refund` runs.

Recommendation for integrators: before funding an SPL intent, inspect the mint
and reject (or explicitly accept the risk of) mints carrying an uncontrolled
freeze authority (either token standard), or the Token-2022 extensions
`PermanentDelegate` or `TransferHook`. `TransferFeeConfig` mints are usable but
deliver net-of-fee amounts.

---

## Build

### a) What you need

This crate targets `pinocchio 0.11`, which has an MSRV of **Rust 1.89**, so both the host compiler and the SBF compiler must be at least 1.89. Two independent toolchains are involved, each used for a different task:

| Toolchain                            | Used by                                        | Required version                                            |
| ------------------------------------ | ---------------------------------------------- | ----------------------------------------------------------- |
| Host Rust (`rustc` / `cargo`)        | `cargo test` (host-side `mollusk-svm` harness) | `1.89.0` (pinned via `rust-toolchain.toml`)                 |
| Agave/Solana CLI (`cargo build-sbf`) | building the on-chain `.so`                    | `agave 3.1.14` (platform-tools `v1.52`, rustc `1.89.0-dev`) |

Key crates (fetched automatically by Cargo):

| Crate         | Version                               |
| ------------- | ------------------------------------- |
| `pinocchio`   | `0.11.1` (`default-features = false`) |
| `mollusk-svm` | `0.13.1` (dev-dependency)             |

Key points:

- Unlike in-process harnesses, `mollusk-svm` executes compiled SBF ELF artifacts (`.so`), so `cargo test` requires a prior `cargo build-sbf` and `SBF_OUT_DIR` pointing at the compiled program binary.
- `cargo build-sbf` does **not** use your host Rust toolchain — it uses the `rustc` bundled in its platform-tools. Verify with `cargo build-sbf --version` (expect `platform-tools v1.52`).
- `pinocchio` is used with `features = ["alloc", "cpi", "copy"]`, so `src/lib.rs` uses the convenience `entrypoint!` macro, which installs the default heap allocator and panic handler. The heap allocator is required: `execute` allocates a `Vec` for the inner CPI account metas.

Validated environment: macOS 13.7.8 (Apple Silicon / `arm64`). Linux `x86_64` works with the same toolchain versions.

### b) How to get there

**From scratch.** Install the two toolchains:

```bash
# Install rustup (skip if already installed)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Host Rust 1.89.0 (auto-installed by rust-toolchain.toml on first cargo run in
# this folder; to install it explicitly):
rustup toolchain install 1.89.0 --component rustfmt --component clippy

# Agave/Solana CLI 3.1.14 (provides cargo build-sbf + platform-tools v1.52)
agave-install init 3.1.14
#   ...or, if agave-install is not yet present:
#   sh -c "$(curl -sSfL https://release.anza.xyz/v3.1.14/install)"

# macOS only: system linker (skip if Xcode CLT already installed)
xcode-select --install
```

**If you already have other versions installed.** Host Rust and the Agave CLI are selected independently:

```bash
# Host Rust (affects `cargo test`). This crate already pins 1.89.0 via
# rust-toolchain.toml, so cargo picks it up automatically inside this folder.

# Agave/Solana CLI (affects `cargo build-sbf`). This sets the *globally active*
# release for your machine, so re-init it when you come back to this crate:
agave-install init 3.1.14
```

Verify both before building:

```bash
rustc --version                    # expect 1.89.0 inside this folder
cargo build-sbf --version          # expect solana-cargo-build-sbf 3.1.14 / platform-tools v1.52
```

### Commands

```bash
# Compile the on-chain program (produces target/deploy/intent_factory.so)
cargo build-sbf

# Run host-side tests (mollusk-svm) against the compiled .so
SBF_OUT_DIR=target/deploy cargo test
```

The host Rust pin here (`rust-toolchain.toml`, 1.89.0) is folder-local and does
not affect other projects.

For per-instruction transaction-byte sizing (what `execute`/`refund` can carry within the 1232-byte limit), see [`SIZE.md`](./SIZE.md).
