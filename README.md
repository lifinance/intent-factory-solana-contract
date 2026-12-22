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

Audited twice by Pashov Audit Group.

**Variants 0–2, July 2026** ([findings](https://github.com/PashovAuditGroup/LiFi_IntentFactory_July26_MERGED/issues)) — two Low-severity findings:

- **L-01**: withheld transfer fees on a Token-2022 vault block its close. Resolved without a program change:
  any transaction that closes such a vault must first run the permissionless `HarvestWithheldTokensToMint`.
- **L-02**: refunds to memo-required Token-2022 accounts failed. Fixed in #2: the program sends a memo right
  before the transfer. Re-audited as closed.

Audit report: [`audits/Li-Fi-security-review_2026-07-27.pdf`](./audits/Li-Fi-security-review_2026-07-27.pdf).

**Variants 3–4, October 2026** ([findings](https://github.com/PashovAuditGroup/LIFI_October26_MERGED/issues)) — one
Informational finding, at `a5e3fd3` (tag `v2.0.0-audited`):

- **I-01**: lamports sent to a wrapped-SOL custody address above the rent reserve make `execute_bridge`
  revert with `CustodyDeltaMismatch`. Acknowledged without a program change: the vault stays refundable, a
  new order has a new custody address, and wrapped SOL is not a source the lane serves. See
  [What v2 does not support](#what-v2-does-not-support).

The report of this review is added under `audits/` when it is delivered.

**The audited v1 bytes are reproduced by `main` at `9c4b661` (tag `v1.0.0-audited`).** The L-02 fix landed in #2, so that commit compiles to the same bytes that were audited and deployed.

> **`execute_bridge` (variant 3) and `refund_foreign_bridge` (variant 4) were added after the first audit
> and are covered by the second.** A build that contains them does not match the v1 audited hash below. The addition
> is **purely additive**: `execute.rs`, `refund.rs`, `refund_foreign.rs`, `helpers.rs`, `constants.rs`
> and `intent_hash.rs` are identical to `9c4b661`, which rebuilds the audited bytes. Tests pin
> `execute.rs` by sha256 (`bridge::cpi_scan::tests::execute_rs_is_unchanged_since_the_audit`) and
> `execute_bridge`'s copy of `inner_account_meta` (`inner_account_meta_is_pinned_to_execute`), and
> `proptest_bridge` holds its CPI framing parser against `parser_mirror`.
>
> Other changes to pre-existing files: module declarations and `v1` feature gates in `src/lib.rs` and
> `src/instructions/mod.rs`, two dispatcher arms in `src/lib.rs`, error codes 19–35 in `src/errors.rs`,
> and in `Cargo.toml` the `v1` feature (on by default), one dependency and one dev-dependency.
>
> The scope of the second audit is variants `3` and `4`: `src/bridge/`,
> `src/instructions/execute_bridge.rs`, `src/instructions/refund_foreign_bridge.rs`, error codes 19–35
> and their dispatcher arms. It is the same whether the full build or the bridge-only build is deployed
> (see [`DEPLOY.md`](./DEPLOY.md)).

| | |
|---|---|
| Program id | `CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz` |
| Deployed slot | `472991607` (2026-11-23, upgraded in place to the verifiable build of the same commit; first deployed in `440095082`) |
| Binary | 107,408 bytes, sha256 `48635b39eca8e393da4b00bc3ae888aa38a0183fa4cda296fb6020a687612e5b` ([verifiable build](./DEPLOY.md#verifiable-build)) |
| Audited binary | sha256 `62fc710fedba17f7b115e1d2b399466d632c6226be1f7f8a989df68c0ef1320f`: the native build of the same source, deployed until that upgrade. 289 bytes differ, all from a standard-library path the toolchain embeds |
| Source commit | `39e0536` (tag `v1.0.0-deployed`); a native build of it, or of `main` at `9c4b661`, gives the audited binary |
| Verified build | [OtterSec](https://verify.osec.io/status/CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz), 2026-11-23 |

Variants 3–4 are live as a separate bridge-only program
([option B in `DEPLOY.md`](./DEPLOY.md#option-b-the-bridge-only-program)):

| | |
|---|---|
| Program id | `B7HuaQfzmZJNbysz5dceFpRbeJSx9Uwni9MSyYoJms4P` |
| Deployed slot | `470619011` (2026-11-17, upgraded in place; first deployed in `459261788`) |
| Binary | 58,464 bytes, sha256 `3af916951bc08dfb0d5c0fccdf5909f4990ace3a0bd6864a50c9435d11542e37` ([verifiable build](./DEPLOY.md#verifiable-build)) |
| Source commit | `a5e3fd3` (tags `v2.0.0-audited` and `v2.0.0-rc2`; PR #5 squashed, tree-identical to `2dd5269`), built with `--no-default-features` |
| Verified build | [OtterSec](https://verify.osec.io/status/B7HuaQfzmZJNbysz5dceFpRbeJSx9Uwni9MSyYoJms4P), 2026-11-17, and again on 2026-11-23 under the current upgrade authority |

**Production deployments end frozen.** Their upgrade authority is removed, so no key can change the code
that signs for funded intent PDAs; until then, that authority is a trust assumption. See
[`DEPLOY.md`](./DEPLOY.md#production-deployments-are-frozen).

### Verify a build against the audited deployment

The deployed bytes are the verifiable build of `39e0536`. Rebuild it in the pinned image and compare the
hashes, which is what the OtterSec status above replays:

```bash
git checkout v1.0.0-deployed   # 39e0536
solana-verify build \
  -b solanafoundation/solana-verifiable-build@sha256:f6b78c98ddb1774af9cf1b5ca00ccff4dac002eded106b4d44560c2c6be4188d \
  --library-name intent_factory "$PWD"
solana-verify get-executable-hash target/deploy/intent_factory.so
solana-verify get-program-hash CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz -u mainnet-beta
```

Both commands must print `c9c77ac22e9ec2826bb582e8994984aa88ee2a23a5f1166f075a4d6205c9690e`.

The audited binary is the native build, which the program ran until 2026-11-23:

```bash
git checkout v1.0.0-audited   # main at 9c4b661
cargo clean && cargo build-sbf && shasum -a 256 target/deploy/intent_factory.so
```

The file must be 107,408 bytes and hash to `62fc710f…1320f`. That hash was produced on macOS; a native
build on another host can embed a different standard-library path.

Anchor on the **binary hash**, not commit SHAs. The audit report's scope is `c6a9cea` (tag
`v1.0.0-audit-scope`), which #1 squash-merged into `main` unchanged. The L-02 fix is on
`fix/L02-memo-token-refunds` (the fix review cites `72e0b44`; the deployed build is `39e0536`), and #2
squash-merged a cherry-pick of it. So `main`'s commit ids differ while its build matches the audited
bytes.

A build of the current tree includes variants 3–4 and does not match, hence the checkout; the builds
and both deployment options are in [`DEPLOY.md`](./DEPLOY.md).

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
address the same PDA, and a v2 intent is recoverable **only** by variant `4`. Variants `0`–`2` are
compiled only with the `v1` cargo feature, which is on by default (see [Commands](#commands)).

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
  marker on the PDA. On a drained intent, `execute` fails: an SPL intent's
  source ATA is closed (`InvalidSourceAta`), and a SOL intent's empty vault
  cannot fund nonzero mins. `refund` fails the same way on SPL and is a no-op
  on SOL. Either way, a replay cannot deliver anything. Do **not** create
  zero-min intents: they guarantee nothing and a zero-min `execute` is a
  trivially satisfiable no-op.

---

## `execute` (`variant = 0`)

### High-level flow

1. Parse data prefix (`amount_in`, `salt`, `transfer_nb`, `mins[]`, `cpi_count`).
2. Parse account header and source type (SOL or SPL ATA source).
3. Rebuild intent hash and verify PDA.
4. Snapshot transfer-check destination balances.
5. Execute `cpi_count` CPIs via `invoke_signed`.
6. Enforce postconditions:
   - source drained (`SOL`: PDA lamports `0`, `SPL`: source ATA amount `0` and PDA lamports `0`)
   - each destination delta `>= min[i]`
7. Cleanup:
   - `SPL`: close source ATA to executor
   - Both: any PDA residual lamports are swept (in step 6b, before the drain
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

1. `executor` (signer; SPL path writable: it funds `refund_ata` if missing and receives the `pda_ata` rent)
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

The SOL sweep and SPL transfer/close reuse the same helpers as `refund`. The
only differences are the data-supplied bound mint, the `refund`-or-`executor`
signer, and the SPL rent payer and recipient: that signer, not always the
`executor`.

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
3. `refund` (recovery destination; signer if it is the trigger; writable on the SOL path)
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

## Cross-chain (v2) architecture

Variants `3`–`4` handle **cross-chain** intents: the vault's tokens leave Solana through a **carrier**
(a cross-chain settlement program) and are delivered on another chain. `execute_bridge` cannot observe
the destination chain, so it binds the carrier instruction it is about to run. It has six parts:

1. **Carrier CPI decoding.** The CPI section is scanned before anything is invoked, and exactly one
   top-level CPI must call the lifiIntents settler (CPIs made by companion programs are not
   inspected). `lifi_intents::decode` (`src/bridge/lifi_intents.rs`) parses the instruction, checks it
   against the carrier's own accounts and pinned constants, and derives the carrier's custody (escrow)
   account.
2. **`CarrierFacts`.** The decoder's only output (`src/bridge/policy.rs`) and the single interface
   between the decoder and the policy: input token and amount, destination terms, promised output,
   account slots, custody account, and when the carrier's refund opens. The decoder is given only the
   carrier's bytes and accounts plus the verified source mint and token program; it is never told which
   account is the PDA or the executor and never sees the rates.
3. **Policy bind.** `policy::bind` (`src/bridge/policy.rs`) checks `CarrierFacts` against the intent.
4. **Commitment.** The deposit address is re-derived from the committed fields, with the destination
   terms taken from the decoded carrier bytes, and must equal the `pda` account.
5. **CPI execution.** Every CPI runs in order, signed by the intent PDA, under
   [`execute`'s CPI safety model](#cpi-safety-model). Companion CPIs, such as a fee transfer, may run
   alongside the carrier CPI.
6. **Custody assertion.** Before the CPIs, the custody account must be the derived one and its balance
   is snapshotted. After them, it must have received exactly the amount the carrier declared, the
   source ATA must be empty and the PDA must hold no lamports.

`refund_foreign_bridge` uses only the commitment; it has no carrier, decoder or policy step.

---

## Binds enforced

`execute_bridge` succeeds only if its instruction data is well-formed, the carrier checks under
[Supported carrier](#supported-carrier-lifiintents) pass, and every bind below holds:

| Bind | Error |
| --- | --- |
| Deposit address: re-derived from `funder`, mint, `executor`, both rates, the nonce (omitted when perpetual), and the destination chain, recipient and token decoded from the carrier; it must equal `pda` | `InvalidPda` |
| Executor signature | `MissingRequiredSignature` |
| Source: `pda_ata` is the PDA's canonical SPL Token / Token-2022 ATA | `WrongTokenProgram`, `InvalidSourceAta` |
| Carrier: exactly one top-level CPI targets the lifiIntents settler | `NoCarrierCpi`, `MultipleCarrierCpis` |
| Input token: the carrier takes the intent's mint | `CarrierDataMismatch` |
| Input floor: the carrier takes a non-zero amount, at least the `min_in_rate` share of the vault balance | `BridgeAmountBelowMin` |
| Output floor: the carrier promises at least `min_out_rate` per unit taken | `BridgeOutputBelowMin` |
| Carrier accounts: the carrier debits the PDA and `pda_ata`, names the intent's mint and token program, and has the executor as rent payer | `CarrierAccountMismatch` |
| No destination call | `MalformedCarrierData` |
| Refund horizon: the carrier's refund opens at most `lifi_intents::MAX_REFUND_HORIZON` (3 days) after execution | `BridgeRefundHorizonTooLong` |
| Custody account: the carrier credits the escrow account derived from its own bytes | `CustodyAccountMismatch` |
| Custody amount: the escrow receives exactly the amount the carrier declared | `CustodyDeltaMismatch` |
| Drain: `pda_ata` ends empty and the PDA holds no lamports | `FromAtaNotEmpty`, `SolSourcePdaNotDrained` |
| CPI sandbox: no self-CPI, no loader callee, inner signers only the PDA or executor, no writable escalation | `CpiToSelfNotAllowed`, `CpiProgramDenied`, `InnerSignerNotAllowed`, `WritableEscalationNotAllowed` |

`refund_foreign_bridge` binds the deposit address (rebuilt from instruction data), the signer (`funder`
or `executor`) and the recovery destination (`funder`, or its canonical ATA). It also checks
`from_program`, the source ATA, the mint, and the ATA and Memo program ids.

---

## Supported carrier: lifiIntents

`lifiIntents` is the only supported carrier.
Every `execute_bridge` must make exactly one CPI to it.

| | |
| --- | --- |
| Program | `LiFiRp8RM7nJUZyUYC9FPPpDr7sAy5XPfBN6ABzBgT7` (LI.FI OIF `InputSettlerEscrow`) |
| Instruction | `open(order: StandardOrder)`, discriminator `e4dc9b47c7bd3c2d`, 11 inner accounts |
| Refund | an unfilled order refunds to its `user`, which must be the intent PDA |
| Refund horizon | 3 days, as on EVM (D43). `refund_after` is `expires`: the settler's permissionless `refund` succeeds from that second on. Its `refund_on_non_fill` opens earlier but needs an oracle attestation |
| Custody | `ATA(order_context, mint, from_program)`, where `order_context = PDA(["order_context", keccak256(borsh(order))])` under the carrier program |
| Bound inner accounts (0-based, callee not counted) | `0` sponsor = executor, `1` user = intent PDA, `3` user token = `pda_ata`, `4` order_context = PDA derived from the order, `6` escrow = custody, `7` mint = intent mint, `8` token program = `from_program` |
| Decoder | `lifi_intents::decode` in `src/bridge/lifi_intents.rs` |

Refused by the decoder:

- a discriminator other than `open`, or data shorter than 8 bytes (`UnknownCarrierInstruction`);
- an output count other than one, a non-empty `callback_data`, an `outputs[0].context` that is neither
  empty nor the 37-byte `0xe0` exclusive-filler shape, a destination chain id wider than u64, an output
  amount wider than u128, or trailing bytes (`MalformedCarrierData`);
- a payload that ends early (`InsufficientData`);
- an `origin_chain_id` other than Solana mainnet (`1151111081099710`), or an order `user` that differs
  from its own user account (`CarrierDataMismatch`);
- an account count other than 11, or an `order_context` account that is not the PDA derived from the
  order (`CarrierAccountMismatch`).

The carrier's trust roots are pinned as code constants (`CarrierDataMismatch` otherwise). They are not
part of the commitment, and changing them requires deploying a new build of the program:

- `input_oracle` = `AT9CvSMc1pq8SfrXagsb9VLGV8foJHaPMfoKK645XDiZ`, the state account of LiFi's Wormhole
  oracle program (`LiFixrxyzmt1Degd42wQCsQNhDNLjbrRwtwopX5VUrt`) on Solana
- `outputs[0].oracle` = LiFi's Wormhole oracle on the destination chain, from the table below
- `outputs[0].settler` = `0x75220b7600c300005038432a0000f308e0000068` (`OutputSettlerSimple`)

| Destination | Chain id | `outputs[0].oracle` |
| --- | --- | --- |
| Ethereum | `1` | `0x940a87f18ceb24e58c447851cbb3a57c6fa8d52c` |
| Optimism | `10` | `0x0068f705f4b6739671021c60104239cf94b2c75e` |
| BNB Chain | `56` | `0x940a87f18ceb24e58c447851cbb3a57c6fa8d52c` |
| Polygon | `137` | `0x6941d83e74d3da1c056e34eed97d1fc580ed7f5c` |
| Robinhood Chain | `4663` | `0x00ab70c0a23c3959b9e6c804776c6c27c6a9d7b6` |
| Base | `8453` | `0x935a2dd6ae8153f2c71fa8c1942e1fe0b5a82e72` |
| Arbitrum | `42161` | `0xe1718d27c1abdaa009aa8f4d3bef3afce7d81f80` |

A destination outside the table is refused. The pair replaced the Polymer one
(`49zLKETMq34CUC2E2wL1xvv6uN2AUgyhjVX221mjE3Rw` and `0x008c3800f3ad9b3b662d002e90cc00000000ee17`), which
LiFi retired on Solana and which is refused now.

The settler itself is a third-party program. It was upgradeable when this lane was written
(authority `DED5bXSyFUL8YDFF8jZ5o7Aj7vpzhKvS8CgKw6MYHQY1`) and had no upgrade authority when read on
2026-12-22, so its behaviour, including when its `refund` opens, which `refund_after` relies on, can no
longer change. The tests run a pinned dump of its mainnet ELF; `tests/fixtures/README.md` covers the pin
and the re-dump.

---

## `execute_bridge` (`variant = 3`)

Executes a cross-chain intent through one carrier CPI plus any companion CPIs the route needs.

### Commitment (v2)

```text
terms = dest_chain_id (u64 LE) ‖ recipient (32) ‖ dest_token (32)                     // 72 bytes
salt  = sha256("isv2-salt" ‖ funder ‖ terms [‖ nonce (u64 LE)])                       // no nonce when perpetual
hash  = sha256("isv2" ‖ funder ‖ mint ‖ salt ‖ executor
               ‖ 0x01 ‖ program_id ‖ min_in_rate (u64 LE) ‖ min_out_rate (u128 LE))   // 189-byte preimage
PDA   = find_program_address(["intent", hash], program_id)
```

- `execute_bridge` rebuilds `terms` and the salt from the carrier bytes.
- `mint` is the source ATA's mint; `0x01` is a constant and `program_id` is this program's id.
- `recipient` and `dest_token` are hashed as the carrier's 32-byte words, without normalization. By
  convention an EVM address is right-aligned: 12 zero bytes, then 20.
- The deposit amount is not committed. Deposits with the same funder, mint, executor, terms, nonce and
  rates share an address. A perpetual intent (`flags` bit 0) leaves the nonce out of the salt. The
  program keeps no consumed state for either kind.

Floors, with `S = 1e18` and `D` = the `pda_ata` balance read before any CPI:

```text
input_amount  > 0
input_amount  · S ≥ D            · min_in_rate     // BridgeAmountBelowMin
output_amount · S ≥ input_amount · min_out_rate    // BridgeOutputBelowMin
```

`input_amount` is the amount the carrier declares it will take; `output_amount` is the destination
output it promises. Both rates are fixed-point integers over `S` (`src/bridge/ratio.rs`), and a zero
rate sets no floor. The program compares products and never divides.

### `execute_bridge` instruction data layout (`rest` after variant byte)

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| `0` | `1` | `flags` | bit 0 = perpetual; any other bit is refused (`InvalidBridgeFlags`) |
| `1` | `8` | `nonce` | `u64` LE; must be `0` when perpetual |
| `9` | `8` | `min_in_rate` | `u64` LE |
| `17` | `16` | `min_out_rate` | `u128` LE |
| `33` | `1` | `cpi_count` | `1..=16` |
| `34` | variable | CPI blocks | framed as in [`execute`](#one-cpi-block); trailing bytes are refused |

### `execute_bridge` accounts

| # | Account | Notes |
| --- | --- | --- |
| `1` | `executor` | signer, writable; hashed; the carrier's rent payer; receives the source ATA rent |
| `2` | `pda` | writable; the intent vault |
| `3` | `funder` | readonly; hashed as the depositor |
| `4` | `from_program` | SPL Token or Token-2022 |
| `5` | `pda_ata` | writable; canonical `ATA(pda, mint, from_program)` |
| `6`… | CPI slices | per CPI: callee program id, then its inner accounts |

The custody account is an inner account of the carrier CPI (lifiIntents inner account `6`).

### High-level flow

1. Parse the prefix.
2. Read the header. `executor` must sign.
3. Require an SPL Token or Token-2022 `from_program`. Verify `pda_ata`, then read the mint and `D` from it.
4. Scan every CPI block without invoking it: framing, self-CPI, the loader denylist, exact consumption,
   and exactly one carrier CPI.
5. Decode the carrier CPI into `CarrierFacts` and run `policy::bind`.
6. Rebuild the salt, hash and PDA from the decoded terms, and require the result to equal `pda`. On a
   mismatch, the recomputed salt and hash are logged with `sol_log_data` and the instruction fails with
   `InvalidPda`.
7. Take the custody account from the carrier slot `bind` checked, and snapshot its token balance.
8. Invoke every CPI in order, signed by the PDA.
9. Require a `pda_ata` balance of `0`, PDA lamports of `0`, and a custody delta equal to the declared
   input amount.
10. Close `pda_ata`, sending its rent to the executor.

Lamports on the PDA fail step 9 unless a CPI in the route moves them; `refund_foreign_bridge` recovers
them.

---

## `refund_foreign_bridge` (`variant = 4`)

Recovers one asset per call from a v2 intent PDA to the `funder`: the PDA's native SOL, or the full
balance of the PDA's canonical ATA for any SPL Token / Token-2022 mint, including the bound mint.
Apart from a successful `execute_bridge`, it is the only way funds leave a v2 vault. It covers a
deposit that is never executed, and a carrier refund returned to the PDA after execution.

### Authorization

The `funder` **or** the `executor` must sign (`MissingRequiredSignature` otherwise). Funds go only to
the `funder` (SOL) or its canonical ATA (SPL), whoever signs. The funder can therefore cancel a live
intent. If neither can sign, the funds stay in the vault.

### `refund_foreign_bridge` instruction data layout (`rest` after variant byte)

A fixed 137 bytes, parsed at exact length; bytes `0..33` are `execute_bridge`'s head. Apart from the
`flags` checks, every field only addresses the vault: a wrong value fails `InvalidPda`, and the rates
are not enforced.

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| `0` | `1` | `flags` | bit 0 = perpetual; any other bit is refused (`InvalidBridgeFlags`) |
| `1` | `8` | `nonce` | `u64` LE; must be `0` when perpetual |
| `9` | `8` | `min_in_rate` | `u64` LE |
| `17` | `16` | `min_out_rate` | `u128` LE |
| `33` | `32` | `bound_mint` | the mint the intent hashes (the `pda_ata` mint for an executable intent); independent of the asset recovered |
| `65` | `8` | `terms.dest_chain_id` | `u64` LE |
| `73` | `32` | `terms.recipient` | 32-byte word |
| `105` | `32` | `terms.dest_token` | 32-byte word |

### `refund_foreign_bridge` accounts

| # | Account | Notes |
| --- | --- | --- |
| `1` | `executor` | hashed; signer if it triggers; writable if it pays the SPL rent |
| `2` | `pda` | writable; the intent vault |
| `3` | `funder` | hashed; recovery destination; signer if it triggers; writable on the SOL path and to pay the SPL rent |
| `4` | `from_program` | System (SOL path), or SPL Token / Token-2022 (SPL path) |
| `5` | `pda_ata` | SPL only: writable; canonical source ATA of the recovered mint |
| `6` | `funder_ata` | SPL only: writable; canonical `ATA(funder, mint, from_program)`, created if missing |
| `7` | `mint` | SPL only: the recovered mint |
| `8` | `system_program` | SPL only |
| `9` | `associated_token_program` | SPL only: must be the ATA program |
| `10` | `memo_program` | SPL only: must be SPL Memo v2 `MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr` |

A wrong ATA or Memo program id fails with `IncorrectProgramId`, as in `refund_foreign`. A `mint` other
than the recovered mint, or a `funder_ata` other than `ATA(funder, mint, from_program)`, fails with
`InvalidDestinationAta`.

### High-level flow

1. Parse the 137-byte payload.
2. Read the header. `funder` or `executor` must sign.
3. Select the path from `from_program`. On the SPL path, verify `pda_ata` and read the recovered mint
   from it.
4. Rebuild the v2 commitment from the data and require it to equal `pda`. On a mismatch, the salt and
   hash are logged as in variant `3` and the instruction fails with `InvalidPda`.
5. Recover one asset per call:
   - SOL: transfer every PDA lamport to `funder`.
   - SPL: create `funder_ata` if missing, emit a Memo CPI on Token-2022, `TransferChecked` the full
     balance, then close `pda_ata`. The rent payer and close-rent recipient is the `funder` if it signs
     and is writable, otherwise the `executor` if it signs and is writable (`SignerNotWritable` if neither).

---

## What v2 does not support

- **Token types.** `execute_bridge` bridges SPL Token and Token-2022 sources only. Not supported:
  - native SOL as the bridged asset (`WrongTokenProgram`). Lamports on a v2 PDA are never bridged: a
    route CPI must move them for `execute_bridge` to succeed, otherwise `refund_foreign_bridge`
    recovers them;
  - Token-2022 mints that credit less than the amount sent, such as a non-zero `TransferFeeConfig`
    (`CustodyDeltaMismatch`);
  - Token-2022 `TransferHook` mints with a hook program set. `refund_foreign_bridge` passes no extra
    accounts to `TransferChecked`, and the lifiIntents `open` call has a fixed 11-account list, so
    both instructions revert. While the hook is set, such a deposit cannot leave a v2 vault.
- **On-chain mint screening.** Freeze-authority and `PermanentDelegate` risks apply as for v1; see
  [mint-level risks](#known-limitation-mint-level-risks-spl-token-and-token-2022).
- **Resistance to third-party dust.** Anyone can send lamports to the PDA or tokens to `pda_ata`.
  Lamports must be moved by the route (`SolSourcePdaNotDrained`). Extra tokens raise `D`, must be
  drained (`FromAtaNotEmpty`), and can put a pre-built order below the input floor
  (`BridgeAmountBelowMin`). Execution then needs a new route, or the funds are recovered with
  `refund_foreign_bridge`.
- **A wrapped-SOL source whose custody address was prefunded** (audit I-01). `execute_bridge` reads a
  custody account that does not exist yet as 0, and SPL Token credits a new native-mint account with its
  lamports above the rent reserve. Lamports sent to an order's custody address beforehand therefore make
  the delta exceed the declared input (`CustodyDeltaMismatch`). A new order has a new custody address;
  otherwise the funds are recovered with `refund_foreign_bridge`. Wrapped SOL is not a source the lane
  serves, and a build that serves it must first count those lamports in the baseline.
- **Other carriers.** Only lifiIntents `open` is decoded and bound, and every execution needs exactly
  one such CPI.
- **Destinations without the pinned settlement contracts.** An order must name the output oracle pinned
  for its destination chain and the pinned output settler, both EVM addresses; any other oracle, and any
  destination without a pinned oracle, is refused (`CarrierDataMismatch`).
- **Orders with other than exactly one output, and destination calls.** The decoder refuses both.
- **On-chain checks of some order fields.** The program bounds `expires`, through the refund horizon,
  but not `fill_deadline`, which the carrier's settler enforces. The order `nonce` and the filler and
  start time inside an exclusive-filler `context` are not checked.
- **Proof of delivery.** The program binds the output the carrier promises (`outputs[0].amount`). It
  does not see what arrives on the destination chain.
- **Recovery from carrier escrow.** `refund_foreign_bridge` recovers only what the PDA holds. Funds in
  the carrier's escrow come back only through the carrier's own refund, which goes to the PDA or the
  funder (lifiIntents: the PDA).
- **Untrusted executors.** The executor is trusted, as in v1 (see
  [executor trust model](#executor-trust-model-surplus-and-output-asset)). Companion CPIs are not
  allowlisted and are signed by the PDA. The part of the deposit the carrier does not take, and the PDA's
  lamports, go wherever the executor's CPIs send them. `execute_bridge` does not check other assets the
  PDA holds.

---

## Errors

Custom errors (`ProgramError::Custom(N)`):

| `N`  | Variant                        | Meaning                                                                   |
| ---- | ------------------------------ | ------------------------------------------------------------------------- |
| `0`  | `InvalidPda`                   | Derived PDA mismatch                                                      |
| `1`  | `MinAmountNotMet`              | `execute`: destination delta below min                                    |
| `2`  | `WrongTokenProgram`            | `from_program` is not System / SPL Token / SPL Token-2022; `execute_bridge`: not SPL Token / SPL Token-2022 |
| `3`  | `InvalidTransferNb`            | `transfer_nb == 0` or `> 8`                                               |
| `4`  | `InsufficientData`             | Truncated instruction data                                                |
| `5`  | `NotEnoughAccounts`            | Account list too short                                                    |
| `6`  | `FromAtaNotEmpty`              | `execute` / `execute_bridge`: SPL source ATA not fully drained after CPIs |
| `7`  | `AtaDerivationFailed`          | Associated token address derivation failed                                |
| `8`  | `InvalidCpiCount`              | `execute` / `execute_bridge`: `cpi_count == 0` or `> 16`                  |
| `9`  | `InvalidCpiAccountSpec`        | `execute` / `execute_bridge`: invalid CPI `acc_count` / `override_count` / override position |
| `10` | `CpiToSelfNotAllowed`          | `execute` / `execute_bridge`: inner CPI targets this program              |
| `11` | `CpiProgramDenied`             | `execute` / `execute_bridge`: inner CPI target is on denylist             |
| `12` | `InnerSignerNotAllowed`        | `execute` / `execute_bridge`: unauthorized inner signer escalation        |
| `13` | `WritableEscalationNotAllowed` | `execute` / `execute_bridge`: unauthorized writable escalation            |
| `14` | `SolSourcePdaNotDrained`       | `execute`: PDA lamports after CPIs (and sweep) not equal to `0`; `execute_bridge`: PDA lamports after CPIs not equal to `0` |
| `15` | `InvalidSourceAta`             | SPL source ATA is not canonical/valid for `(pda, mint, token_program)`    |
| `16` | `InvalidDestinationAta`        | `refund` / `refund_foreign`: destination ATA/mint mismatch for the `refund` account; `refund_foreign_bridge`: the same, for the `funder` |
| `17` | `DuplicateTransferDestination` | `execute`: the same destination appears twice in the transfer-check list  |
| `18` | `SignerNotWritable`            | `refund_foreign` / `refund_foreign_bridge`: the eligible signer selected as SPL rent payer is not writable |
| `19` | `InvalidBridgeFlags`           | `execute_bridge` / `refund_foreign_bridge`: unknown `flags` bit, or perpetual intent with a non-zero nonce |
| `20`–`22` | reserved                  | Never raised; the numbers are not reused                                  |
| `23` | `NoCarrierCpi`                 | `execute_bridge`: no CPI targets the lifiIntents settler                    |
| `24` | `MultipleCarrierCpis`          | `execute_bridge`: more than one CPI targets the lifiIntents settler         |
| `25` | `UnknownCarrierInstruction`    | `execute_bridge`: carrier data too short, or an undecoded discriminator   |
| `26` | `MalformedCarrierData`         | `execute_bridge`: carrier payload outside the accepted shape (output count, destination call, context shape, word width, trailing bytes) |
| `27` | `CarrierDataMismatch`          | `execute_bridge`: a decoded carrier field contradicts the intent (input token), the carrier's own `user` account, its origin chain, or a pinned trust root (oracle, settler) |
| `28` | `CarrierAccountMismatch`       | `execute_bridge`: carrier account count wrong, or a carrier CPI account slot missing or not the required account |
| `29` | `BridgeAmountBelowMin`         | `execute_bridge`: the carrier takes less than the committed share of the vault balance (`min_in_rate`), or nothing |
| `30`–`31` | reserved                  | Never raised; the numbers are not reused                                  |
| `32` | `CustodyAccountMismatch`       | `execute_bridge`: the carrier's custody account is not the one derived from the route |
| `33` | `CustodyDeltaMismatch`         | `execute_bridge`: custody received a different amount than declared       |
| `34` | `BridgeOutputBelowMin`         | `execute_bridge`: the carrier promises less destination output per unit taken than the committed rate (`min_out_rate`) |
| `35` | `BridgeRefundHorizonTooLong`   | `execute_bridge`: the carrier's refund opens later after execution than `lifi_intents::MAX_REFUND_HORIZON` |

Non-custom Solana errors used:

- `ProgramError::MissingRequiredSignature` (`execute` / `refund`: executor must sign; `refund_foreign`: the `refund` account or the `executor` must sign; `execute_bridge`: executor must sign; `refund_foreign_bridge`: the `funder` or the `executor` must sign)
- `ProgramError::InvalidInstructionData` (invalid variant, trailing bytes, malformed fixed layout)
- `ProgramError::IncorrectProgramId` (`refund` / `refund_foreign` / `refund_foreign_bridge`: supplied associated-token-program account is not the ATA program, or memo-program account is not SPL Memo v2)

---

## Known limitation: dust griefing on `execute`

`execute` is fail-closed on strict source-drain checks:

- SOL source: PDA lamports must end at exactly `0`.
- SPL source: source ATA token amount must end at exactly `0`.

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
- **SPL vault rent goes to the executor.** When the incoming asset is an SPL
  token, the source ATA is closed at the end of `execute` (and of `refund`)
  and its rent lamports are sent to the executor. When the incoming asset is
  SOL, the lamports that kept the intent PDA rent-exempt are part of the vault
  balance, so on `execute` they follow the surplus rules above.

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
  funds remain unrecoverable.

The executor remains a trusted liveness party for `execute`. Intent creators
should fund intents whose executor they trust, and prefer a `refund` account
they control.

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
- **`TransferFeeConfig`** — fees withheld on the vault ATA block its close, so
  `execute`, `refund` and `refund_foreign` revert unless the transaction first
  runs the permissionless `HarvestWithheldTokensToMint` (L-01). Integrators
  must also account for the fee when setting mins and when reconciling
  refunded balances.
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
`PermanentDelegate` or `TransferHook`. `TransferFeeConfig` mints are usable with
the harvest above, but deliver net-of-fee amounts.

---

## Build

### a) What you need

This crate targets `pinocchio 0.11`, which has an MSRV of **Rust 1.89**, so both the host compiler and the SBF compiler must be at least 1.89. Two independent toolchains are involved, each used for a different task:

| Toolchain                            | Used by                                        | Required version                                            |
| ------------------------------------ | ---------------------------------------------- | ----------------------------------------------------------- |
| Host Rust (`rustc` / `cargo`)        | `cargo test` (host-side `mollusk-svm` harness) | `1.89.0` (pinned via `rust-toolchain.toml`)                 |
| Agave/Solana CLI (`cargo build-sbf`) | building the on-chain `.so`                    | `agave 3.1.14` (platform-tools `v1.52`, rustc `1.89.0-dev`) |

Key crates (fetched automatically by Cargo):

| Crate         | Version                                |
| ------------- | -------------------------------------- |
| `pinocchio`   | `0.11.1` (default features plus `cpi`) |
| `mollusk-svm` | `0.13.4` (dev-dependency)              |

Key points:

- Unlike in-process harnesses, `mollusk-svm` executes compiled SBF ELF artifacts (`.so`), so `cargo test` requires a prior `cargo build-sbf` and `SBF_OUT_DIR` pointing at the compiled program binary.
- `cargo build-sbf` does **not** use your host Rust toolchain — it uses the `rustc` bundled in its platform-tools. Verify with `cargo build-sbf --version` (expect `platform-tools v1.52`).
- A native build is for development and tests. The deployed bridge-only binary comes from the Docker [verifiable build](./DEPLOY.md#verifiable-build), because a native macOS build embeds a different standard-library path and hashes differently.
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

# Formal-verification harnesses for the v2 modules (Kani, about 25 minutes)
cargo kani --harness bridge::

# Bridge-only program: variants 3–4 only; variants 0–2 are refused as unknown.
# It overwrites target/deploy/intent_factory.so, so build it last (DEPLOY.md moves it aside).
cargo build-sbf -- --no-default-features
```

The host Rust pin here (`rust-toolchain.toml`, 1.89.0) is folder-local and does
not affect other projects.

Do not run `cargo fmt` on the whole crate: the audited files are not rustfmt-clean, and reformatting
`execute.rs` breaks its sha256 pin. Format individual files instead.

For per-instruction transaction-byte sizing (what `execute`/`refund` can carry within the 1232-byte limit), see [`SIZE.md`](./SIZE.md).
