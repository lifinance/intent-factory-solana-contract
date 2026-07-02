# intent-factory

Solana program for intent-constrained execution from a PDA vault.

It exposes two instructions:

- `execute` (`variant = 0`): run one or more CPIs, enforce transfer outcomes, then close/sweep the source vault.
- `refund` (`variant = 1`): return vault funds to the `refund` account and close the vault path.

Built with `pinocchio` and tested with
[`mollusk-svm`](https://crates.io/crates/mollusk-svm).

For transaction-byte sizing of the instructions, see [`SIZE.md`](./SIZE.md).

---

## Program overview

### Instruction summary

| Variant | Instruction | File                          | Purpose                                                                     |
| ------- | ----------- | ----------------------------- | --------------------------------------------------------------------------- |
| `0`     | `execute`   | `src/instructions/execute.rs` | Run CPI route, enforce `min` deltas, require source drained, cleanup vault. |
| `1`     | `refund`    | `src/instructions/refund.rs`  | Re-derive same intent PDA and return funds to the `refund` account.         |

The variant byte is the first byte of instruction data; `src/lib.rs` dispatches on it.

### Shared intent/PDA model

Both instructions bind to the same intent hash (see `src/intent_hash.rs`):

- PDA seeds: `[INTENT_PDA_SEED, intent_hash]`
- `INTENT_PDA_SEED = b"intent"`
- preimage domain separator: `b"isv1"`

Hashed fields:

- `refund`
- `mint` (`SystemProgram` for SOL, or `ta.mint` from canonical source ATA for SPL)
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
   - `SPL`: ensure canonical `refund_ata`, create idempotently if needed, transfer full source ATA balance to `refund_ata`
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

---

## Errors

Custom errors (`ProgramError::Custom(N)`):

| `N`  | Variant                        | Meaning                                                                   |
| ---- | ------------------------------ | ------------------------------------------------------------------------- |
| `0`  | `InvalidPda`                   | Derived PDA mismatch                                                      |
| `1`  | `MinAmountNotMet`              | `execute`: destination delta below min                                    |
| `2`  | `WrongTokenProgram`            | `from_program` is not System / SPL Token / SPL Token-2022                 |
| `3`  | `InvalidTransferNb`            | `transfer_nb == 0` or `> 8`                                               |
| `4`  | `InsufficientData`             | Truncated instruction data                                                |
| `5`  | `NotEnoughAccounts`            | Account list too short                                                    |
| `6`  | `FromAtaNotEmpty`              | `execute`: SPL source ATA not fully drained after CPIs                    |
| `7`  | `AtaDerivationFailed`          | Associated token address derivation failed                                |
| `8`  | `InvalidCpiCount`              | `execute`: `cpi_count == 0` or `> 16`                                     |
| `9`  | `InvalidCpiAccountSpec`        | `execute`: invalid CPI `acc_count` / `override_count` / override position |
| `10` | `CpiToSelfNotAllowed`          | `execute`: inner CPI targets this program                                 |
| `11` | `CpiProgramDenied`             | `execute`: inner CPI target is on denylist                                |
| `12` | `InnerSignerNotAllowed`        | `execute`: unauthorized inner signer escalation                           |
| `13` | `WritableEscalationNotAllowed` | `execute`: unauthorized writable escalation                               |
| `14` | `SolSourcePdaNotDrained`       | `execute`: PDA lamports after CPIs (and sweep) not equal to `0`           |
| `15` | `InvalidSourceAta`             | SPL source ATA is not canonical/valid for `(pda, mint, token_program)`    |
| `16` | `InvalidDestinationAta`        | `refund`: destination ATA/mint mismatch for the `refund` account          |
| `17` | `DuplicateTransferDestination` | `execute`: the same destination appears twice in the transfer-check list  |

Non-custom Solana errors used:

- `ProgramError::MissingRequiredSignature` (executor must sign)
- `ProgramError::InvalidInstructionData` (invalid variant, trailing bytes, malformed fixed layout)
- `ProgramError::IncorrectProgramId` (`refund`: supplied associated-token-program account is not the ATA program)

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

## Known limitation: refund requires the executor's signature

The `executor` pubkey is part of the intent preimage, and `refund` requires that
exact account as signer (a different signer changes the hash, so PDA
verification fails). There is no time-gated or permissionless fallback: if the
executor key is lost, or the executor never submits `execute` or `refund`,
funds in the intent PDA (or its source ATA) are not recoverable on-chain by the
`refund` account.

This is by design: the executor is a trusted liveness party in this model.
Intent creators must only fund intents whose executor they trust to eventually
either execute or refund.

---

## Known limitation: mint-level risks (SPL Token and Token-2022)

The transfer funding an intent (SOL to the PDA, or SPL to the PDA's ATA)
happens **before** any instruction of this program runs, so the program cannot
screen the mint at deposit time. Mint risk must be assessed **off-chain,
before funding**.

Applies to **both** SPL Token and Token-2022 mints:

- **Freeze authority** — a mint with an external freeze authority can have the
  vault ATA frozen at any time, permanently blocking both `execute` and
  `refund`.

Token-2022 extensions only:

- **`TransferFeeConfig`** — fee mints are supported, but integrators must
  account for the fee when setting mins and when reconciling refunded
  balances.
- **`TransferHook`** — transfer-hook mints require extra accounts that neither
  `refund` nor the token-move helper forwards, so the `TransferChecked` CPI
  reverts. For such mints `refund` always reverts; recovery is only possible
  through a cooperative `execute` route in which the executor supplies the
  hook's extra accounts as part of its own CPI.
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
