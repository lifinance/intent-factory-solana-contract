# intent-factory (Solana)

Solana program (`pinocchio`, no Anchor) for intent-constrained execution from a PDA vault. Three
instructions, dispatched on the first byte of instruction data in `src/lib.rs`: `execute` (0),
`refund` (1), `refund_foreign` (2). Audited by Pashov Audit Group and deployed on mainnet as program
`CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz`; README.md has the binary hash and how to verify a build.

## Ownership

API Expansion squad, reviewers Daniela (`@melianessa`) and Joao (`@jamado95`).
Review channel: `#dev-sc-review`.

## Layout

| Path | What lives there |
| --- | --- |
| `src/lib.rs` | Entrypoint and instruction dispatch |
| `src/instructions/` | `execute.rs`, `refund.rs`, `refund_foreign.rs` |
| `src/intent_hash.rs` | Intent preimage and PDA derivation (seed `b"intent"`, domain `b"isv1"`) |
| `src/constants.rs` | Size bounds (`MAX_TRANSFER_NB`, `MAX_CPI_NB`, ...) |
| `src/helpers.rs`, `src/errors.rs` | Shared parsing helpers, error codes |
| `src/parser_mirror.rs` | Host-only copy of the `execute` CPI parser for property tests and kani proofs; never in the on-chain binary |
| `tests/` | `mollusk-svm` tests per instruction, `proptest_parser.rs`, fixtures (`spl_memo.so`) |
| `audits/` | Security review report (PDF) |
| `SIZE.md` | Transaction-byte sizing against the 1232-byte packet limit |

## Commands

Toolchains: host Rust 1.89.0 (pinned by `rust-toolchain.toml`) and Agave/Solana CLI 3.1.14 for
`cargo build-sbf`; README.md "Build" has the install steps. There is no CI in this repo.

```bash
cargo build-sbf                              # builds target/deploy/intent_factory.so
SBF_OUT_DIR=target/deploy cargo test         # mollusk-svm runs the compiled .so, so build first
cargo fmt --check                            # reports existing diffs in src/ today
cargo clippy
```

No env file: the program reads no environment variables, and the tests need only `SBF_OUT_DIR`.

## Conventions

- The deployed program is anchored on its binary hash, not on commit ids. A change to code that is
  compiled into the on-chain binary (everything under `src/` except the host-only
  `src/parser_mirror.rs`) changes the bytes, so it needs a new audit and redeploy decision by the
  owner; keep docs and test changes separate from program changes.
- `src/parser_mirror.rs` must stay a faithful copy of the inlined parser in
  `src/instructions/execute.rs`; update both together.
- Read the README "Known limitation" and "Executor trust model" sections before changing
  `execute` or the refund paths: `amount_in` is not checked on-chain, replay protection is economic,
  zero-min intents guarantee nothing.
- Release builds keep `overflow-checks = true` (`Cargo.toml`); do not remove it.

## Deeper docs

- [README.md](README.md): instruction layouts, accounts, errors, known limitations, build setup.
- [SIZE.md](SIZE.md): per-instruction byte budgets.
