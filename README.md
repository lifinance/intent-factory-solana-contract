# intent-factory (pinocchio)

Solana program for intent-constrained execution from a PDA vault, built on
[`pinocchio`](https://crates.io/crates/pinocchio) (zero-dependency, `no_std`,
zero-copy).

It exposes two instructions:

- `execute` (`variant = 0`): run one or more CPIs, enforce transfer outcomes, then close/sweep the source vault.
- `refund` (`variant = 1`): return vault funds to the funder and close the vault path.

Built with `pinocchio` (no Anchor) and tested with
[`mollusk-svm`](https://crates.io/crates/mollusk-svm).

For transaction-byte sizing of the instructions, see [`SIZE.md`](./SIZE.md).

---

## Program overview

### Instruction summary

| Variant | Instruction | File                          | Purpose                                                                     |
| ------- | ----------- | ----------------------------- | --------------------------------------------------------------------------- |
| `0`     | `execute`   | `src/instructions/execute.rs` | Run CPI route, enforce `min` deltas, require source drained, cleanup vault. |
| `1`     | `refund`    | `src/instructions/refund.rs`  | Re-derive same intent PDA and return funds to funder.                       |

The variant byte is the first byte of instruction data; `src/lib.rs` dispatches on it.

### Shared intent/PDA model

Both instructions bind to the same intent hash (see `src/intent_hash.rs`):

- PDA seeds: `[INTENT_PDA_SEED, intent_hash]`
- `INTENT_PDA_SEED = b"intent"`
- preimage domain separator: `b"isv1"`

Hashed fields:

- `funder`
- `mint` (`SystemProgram` for SOL, or `ta.mint` from canonical source ATA for SPL)
- `amount_in`
- `salt`
- `executor`
- `transfer_nb`
- `transfer_destinations[]`
- `transfer_min_amounts[]`

CPI payload bytes are **not** hashed.

---

## `execute` (`variant = 0`)

### High-level flow

1. Parse data prefix (`amount_in`, `salt`, `transfer_nb`, `mins[]`, `cpi_count`).
2. Parse account header and source type (SOL or SPL ATA source).
3. Rebuild intent hash and verify PDA.
4. Snapshot transfer-check destination balances.
5. Execute `cpi_count` CPIs via `invoke_signed`.
6. Enforce postconditions:
   - source drained (`SOL`: PDA at rent minimum, `SPL`: source ATA amount `0`)
   - each destination delta `>= min[i]`
7. Cleanup:
   - `SPL`: close source ATA to executor
   - `SOL`: sweep PDA lamports to executor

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

Trailing bytes after last CPI block are rejected (`InvalidInstructionData`).

### `execute` accounts

Header:

1. `executor` (signer, writable)
2. `pda` (writable vault)
3. `funder` (readonly)
4. `from_program` (`SystemProgram` or `spl_token` / `spl_token_2022`)

SPL-only:

5. `pda_ata` (writable source ATA; the program reads `ta.mint` from its unpacked `TokenAccount` rather than taking a separate mint account)

Then, in order:

6. transfer-check destinations (`transfer_nb` accounts, writable)
7. CPI slices — for each CPI: callee program id followed by its inner accounts

### CPI safety model

- No CPI to this program (`CpiToSelfNotAllowed`).
- Denylist blocks legacy and upgradeable BPF loaders (`CpiProgramDenied`).
- Inner signer override allowed only for `executor` or `pda` (`InnerSignerNotAllowed`).
- Writable escalation above outer metas is forbidden (`WritableEscalationNotAllowed`).

---

## `refund` (`variant = 1`)

### High-level flow

1. Parse full intent preimage from data (`amount_in`, `salt`, `transfer_nb`, dest+min pairs).
2. Parse account header and source type (SOL or SPL ATA source).
3. Rebuild intent hash and verify PDA.
4. Return funds:
   - `SOL`: close/sweep PDA to `funder`
   - `SPL`: ensure canonical `funder_ata`, create idempotently if needed, transfer full source ATA balance to `funder_ata`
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
3. `funder` (SOL path writable; SPL path readonly owner of destination ATA)
4. `from_program` (`SystemProgram` or `spl_token` / `spl_token_2022`)

SPL-only tail:

5. `pda_ata` (writable source ATA)
6. `funder_ata` (writable destination ATA)
7. `mint` (readonly)
8. `system_program` (readonly, ATA create CPI)
9. `associated_token_program` (readonly)

---

## Errors

Custom errors (`ProgramError::Custom(N)`):

| `N`  | Variant                        | Meaning                                                                        |
| ---- | ------------------------------ | ------------------------------------------------------------------------------ |
| `0`  | `InvalidPda`                   | Derived PDA mismatch                                                           |
| `1`  | `MinAmountNotMet`              | `execute`: destination delta below min                                         |
| `2`  | `WrongTokenProgram`            | `from_program` is not System / SPL Token / SPL Token-2022                      |
| `3`  | `InvalidTransferNb`            | `transfer_nb == 0` or `> 8`                                                    |
| `4`  | `InsufficientData`             | Truncated instruction data                                                     |
| `5`  | `NotEnoughAccounts`            | Account list too short                                                         |
| `6`  | `FromAtaNotEmpty`              | `execute`: SPL source ATA not fully drained after CPIs                         |
| `8`  | `InvalidCpiCount`              | `execute`: `cpi_count == 0` or `> 16`                                          |
| `9`  | `InvalidCpiAccountSpec`        | `execute`: invalid CPI `acc_count` / `override_count` / override position      |
| `10` | `CpiToSelfNotAllowed`          | `execute`: inner CPI targets this program                                      |
| `11` | `CpiProgramDenied`             | `execute`: inner CPI target is on denylist                                     |
| `12` | `InnerSignerNotAllowed`        | `execute`: unauthorized inner signer escalation                                |
| `13` | `WritableEscalationNotAllowed` | `execute`: unauthorized writable escalation                                    |
| `14` | `SolSourcePdaNotDrained`       | `execute`: SOL PDA lamports after CPIs not equal to `Rent::minimum_balance(0)` |
| `15` | `InvalidSourceAta`             | SPL source ATA is not canonical/valid for `(pda, mint, token_program)`         |
| `16` | `InvalidDestinationAta`        | `refund`: destination ATA/mint mismatch for funder                             |

Code `7` is reserved.

Non-custom Solana errors used:

- `ProgramError::MissingRequiredSignature` (executor must sign)
- `ProgramError::InvalidInstructionData` (invalid variant, trailing bytes, malformed fixed layout)

---

## Known limitation: dust griefing on `execute`

`execute` is fail-closed on strict source-drain checks:

- SOL source: PDA must end at exactly `Rent::minimum_balance(0)`.
- SPL source: source ATA token amount must end at exactly `0`.

Because PDA/ATA addresses are deterministic and public, third parties can send dust to the source before `execute`, causing otherwise-valid execution to fail these invariants.

This is a liveness/griefing tradeoff, not a direct fund-loss vector. Funds remain recoverable through `refund`:

- SOL refund sweeps full current PDA lamports to funder.
- SPL refund transfers full current source ATA token balance to `funder_ata` (source ATA close rent follows configured recipient policy).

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
- With `pinocchio`'s `default-features = false`, the convenience `entrypoint!` macro is gated behind the `alloc` feature and is unavailable. `src/lib.rs` therefore wires the entrypoint manually with `program_entrypoint!` + `no_allocator!` + `nostd_panic_handler!`. Enable default features if you want `entrypoint!` and a heap allocator.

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
