# Deploy runbook — bridge-only program (variants 3 and 4)

A **second, separate** mainnet program carrying only the cross-chain instructions:
`execute_bridge` (variant 3) and `refund_foreign_bridge` (variant 4). The v1
same-chain program `CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz` is not touched
by this deployment — see [`DEPLOY.md`](./DEPLOY.md) for that one.

## Why a separate program rather than an upgrade

Upgrading the existing program would replace an audited binary with one carrying
unaudited code. A separate address avoids that entirely:

* The audited program keeps serving same-chain intents at its audited bytes, and
  its `Last Deployed In Slot` stays at the original deploy.
* The unaudited cross-chain code lives at its own address, where no v1 intent can
  reach it and no same-chain deposit is ever at risk from a bridge-side bug.
* Isolation is enforced twice over: the `isv1` and `isv2` preimage domains cannot
  produce each other's addresses, **and** this build does not compile the v1
  entry points at all, so a v1 instruction sent here is refused as an unknown
  variant before any account is read.

The cost is a second program id to configure and a second rent balance.

> **Superseded on the TypeScript side (2026-09-22).** The services key on a single
> `SOLANA_PROGRAM_ID` for both lanes; production will run the **full build**
> (variants 0–4) under that one id, so no second variable exists. This bridge-only
> deployment serves local cross-chain development: point `SOLANA_PROGRAM_ID` at
> `4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea` and same-chain flows fail, by design.

## Deployment record — first deployment, since closed

> **Closed 2026-09-21** (signature `2oEC4yDU5oayEoacQw1JzqnMGUu6NqaXewAFRHnY34r74XKWrc64rEmFBMSpbfwPwEtDm3izmZSvQzH8FnWQBPM3`, 0.58613548 SOL reclaimed to the payer) and redeployed at `4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea` — see **Redeployment record** below. Kept as the record of the first deployment; the id can never be reused.

Deployed to mainnet in slot `449053071`, verified 2026-09-21.

| | |
|---|---|
| Program id | `2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ` |
| ProgramData address | `8yMzngrKVSguTftHipRhuJNMFGPdToQLXaXyb8AXkVM4` |
| Deploy signature | `2MWf4AZHkUjbn2LCNuDZ31YEiDFMCnRHvRp2YzKJkWSBygv7XPUVt3sPyodrMxu2cCV2PYV4BtgU3T73mNExRqMx` (finalized) |
| Authority at deploy | `FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy` — see the authority note below |
| Data length | 115,208 bytes (exact fit) |
| On-chain sha256 | `f96d0238…b0d7`, byte-identical to the local artifact |
| Source commit | `05d271c` plus the staged `v1` feature gate, branch `feat/exbe-599-execute-bridge` |
| Held in ProgramData | 0.58613548 SOL, recoverable via close |
| Actual cost | 0.587604970 SOL (payer 1.003603227 → 0.415998257) |
| Buffers left open | none |

**The v1 program was not touched.** `CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz` still
reports `Last Deployed In Slot: 440095082`, 107,408 bytes, authority
`6kSVPt33…`, balance 0.74876376 SOL, and its dumped bytes still hash
`62fc710f…1320f` — the audited build, verified again after this deployment.

The deploy needed two attempts: the first stalled on repeated blockhash expiry
against the public `api.mainnet-beta.solana.com` endpoint. Nothing was lost — the
partially written buffer persisted with its full rent, and resuming with
`--buffer` against a paid RPC completed it. Use a paid endpoint from the start.

**Dispatch is not separately re-tested on chain.** The deployed bytes are
byte-identical to the artifact that was run against the full Mollusk suite under
`SBF_OUT_DIR=target/deploy-bridge`: all 27 `execute_bridge` tests pass, the v1
happy paths no longer succeed, and `refund_foreign_bridge` shows only the one
documented divergence. Byte equality carries that result to mainnet.

### Authority note — open decision

The upgrade authority is `FWBFaryt…`, the fleet executor, whose secret sits in
`services/solver/.env`. Anyone with that file can upgrade or close this program.
The v1 program deliberately moved its authority off that key for exactly this
reason. Either accept the exposure for a program that only ever holds in-flight
cross-chain deposits, or run the handover in the authority section below.

## Pending upgrade — `min_out` and the custody slot (2026-09-21)

> **Superseded 2026-09-21 by the close-and-redeploy route in the next section.** Kept because it
> documents the in-place path and the loader's 10,240-byte extend floor.

The bytes deployed above read a **27-byte** `execute_bridge` prefix and a **129-byte**
`refund_foreign_bridge` payload, with custody in a header slot. The current source (EXBE-599
addendum) extends the preimage with a committed destination-output floor `min_out:u128` — 43-byte
prefix, 145-byte refund payload, 197-byte preimage — and drops the custody header slot in favour of
the carrier CPI's own account. **The two encodings are wire-incompatible:** sent to the deployed
program, the first byte of `min_out` would be read as `hint_mask`. Nothing may send the new encoding
to `2djkix1y…` until it is upgraded, and no SDK exists yet that could.

| | |
|---|---|
| Bridge-only build | 116,568 bytes, sha256 `b6f54b0c2acab84cfca7cbdc37f5a1e4c30a69d48e06501abb6295b62b3deaff` |
| Full build | 142,904 bytes, sha256 `42e0b250a0adb19179c69f60efdb685b579ce039fc518b6f6fd9271a56ae31d0` |
| Tests | 216 green on the full build; 32/32 `execute_bridge` and 30/31 `refund_foreign_bridge` against the bridge-only ELF (the one divergence is the documented variant-2 cross-version test) |
| Wrapped sponsored route | 1,124 B, 108 B of headroom (`measure-wrap.mjs`) |
| Extend needed | ProgramData is exact-fit at 115,208 B, but the loader refuses any extend under **10,240 bytes** (seen on mainnet 2026-09-21), so `solana program extend … 10240` → 125,448 B, leaving 8,880 B of headroom |

The upgrade is `solana program deploy target/deploy-bridge/intent_factory.so --program-id
2djkix1y… --upgrade-authority <authority>` after the extend. The authority is still the deploying
key `FWBFaryt…`, which holds SOL, so the extend's signer-pays rule (see `DEPLOY.md`, upgrade path)
is not a blocker here. Re-measure sizes and sha256s at upgrade time rather than reusing this table.

### Upgrade sequence — rehearsed on a local validator 2026-09-21

**Fund first.** An upgrade writes a fresh buffer that must be rent-exempt at the new size *before*
the final transaction refunds it, so the payer needs the buffer rent, the extend top-up and the
fees all at once: about **0.65 SOL** at 5080 lamports/byte (buffer 0.59300364 + top-up 0.05201920
for the 10,240-byte extend + ~0.002 fees). `FWBFaryt…` held 0.416 SOL on 2026-09-21; top it up before step 2 or the buffer
writes fail partway (harmless — see the resume note below — but wasted fees).

```bash
# 1. build the bridge-only artifact and check it; anything but b6f54b0c… is the wrong binary
cargo build-sbf -- --no-default-features && mkdir -p target/deploy-bridge && mv target/deploy/intent_factory.so target/deploy-bridge/intent_factory.so && shasum -a 256 target/deploy-bridge/intent_factory.so

# 2. extend by the loader MINIMUM of 10240, not the 1360-byte delta: mainnet refuses smaller extends
#    ("ExtendProgram requires a minimum of 10240 additional bytes"), and `program deploy`'s own
#    auto-extend requests exactly the delta so it fails the same way. The authority signs and pays;
#    on this program the authority IS the payer.
solana program extend 2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ 10240 -u mainnet-beta

# 3. upgrade in place — no --final, no --max-len
solana program deploy target/deploy-bridge/intent_factory.so --program-id 2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ -u mainnet-beta --with-compute-unit-price 50000 --use-rpc --max-sign-attempts 30

# 4. verify: Data Length 125448, Authority unchanged. The dump is zero-padded to the account
#    length, so hash its first 116568 bytes — that must equal the artifact's sha256.
solana program show 2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ -u mainnet-beta && solana program dump 2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ /tmp/onchain-bridge.so -u mainnet-beta && head -c 116568 /tmp/onchain-bridge.so | shasum -a 256
```

Use a paid RPC for step 3 (`-u <url>`): the public endpoint could not land the original deploy's
buffer writes. If step 3 stops partway, nothing is upgraded and nothing is lost; resume onto the
same buffer with `--buffer <ADDRESS>` from `solana program show --buffers`, never a fresh run.

Rehearsed 2026-09-21 on the dumped mainnet bytes (`f96d0238…`, 115,208 B) with the payer as
authority, twice. The first run extended by the exact 1,360-byte delta, which the local validator
accepted and mainnet then refused — the local validator does not enforce the 10,240 floor, so it
cannot catch this. The second run extended by 10,240: cost 0.0713 SOL at the validator's 6960 rate
(0.0520 on mainnet), the upgrade found enough room and did not extend again, net 0.0006 SOL with
the buffer rent refunded, the dump came back 125,448 bytes with an all-zero tail whose first
116,568 bytes hash to the artifact, authority retained, no buffer left open.

After this upgrade the account is no longer exact-fit: 8,880 B of headroom means later builds up
to 125,448 B upgrade without an extend, and the size check is "the first N bytes of the dump". After the upgrade, extend the **Deployment record** above with the
new slot, signature and sha256, and update `README.md`'s deployed-binary facts.

## Redeployment route (decided 2026-09-21): close, reclaim, deploy fresh

Instead of extending the exact-fit account by the loader's 10,240-byte minimum and upgrading in
place, close `2djkix1y…`, reclaim its rent, and deploy the current source at a **new address**.

Why this is safe now, and only now: the program has exactly one transaction on it — its deploy —
so it was never invoked, and no v2 intent has ever been minted (no software can derive a v2
address yet). Nothing is stranded by closing. A closed program id can never be reused, so the
redeploy needs a new keypair; every place that names the old id (this file, `README.md`,
EXBE-599, EXBE-600) moves to the new one after the deploy lands.

Why it beats the in-place upgrade today: the reclaimed rent funds the fresh deploy with no top-up,
and the new account can carry headroom from the start so the EXBE-607 and EXBE-608 builds upgrade
without another extend.

| | |
|---|---|
| Program to close | `2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ` — returns 0.58613548 SOL to the payer; `deploy-keys/intent_factory-bridge-keypair.json` becomes inert |
| New program id | `4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea` (confirmed unoccupied 2026-09-21) |
| New program keypair | `deploy-keys/intent_factory-bridge-2-keypair.json` (gitignored) — **back it up offline before deploying** |
| Artifact | `target/deploy-bridge/intent_factory.so`, 116,568 B, sha256 `b6f54b0c2acab84cfca7cbdc37f5a1e4c30a69d48e06501abb6295b62b3deaff` |
| Sizing | `--max-len 126808` = artifact + 10,240 B headroom; rent 0.64506348 SOL at 5080/byte. Exact-fit alternative: omit the flag, 0.59304428 SOL, and the next larger build needs the 10,240 extend first |
| Payer after the close | ≈1.002 SOL against ≈0.647 needed |
| Verification | `Data Length` 126808, authority `FWBFaryt…`; the dump is zero-padded, so hash its first 116,568 bytes |

```bash
# 1. artifact — must print b6f54b0c…
cargo build-sbf -- --no-default-features && mkdir -p target/deploy-bridge && mv target/deploy/intent_factory.so target/deploy-bridge/intent_factory.so && shasum -a 256 target/deploy-bridge/intent_factory.so

# 2. close and reclaim — irreversible; the CLI refuses without --bypass-warning
solana program close 2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ --recipient FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy --bypass-warning -u mainnet-beta

# 3. fresh deploy with headroom, over a paid RPC; no --final
solana program deploy target/deploy-bridge/intent_factory.so --program-id deploy-keys/intent_factory-bridge-2-keypair.json --max-len 126808 -u <paid-rpc-url> --with-compute-unit-price 50000 --use-rpc --max-sign-attempts 30

# 4. verify
solana program show 4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea -u mainnet-beta && solana program dump 4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea /tmp/onchain-bridge.so -u mainnet-beta && head -c 116568 /tmp/onchain-bridge.so | shasum -a 256
```

If step 3 stops partway nothing is deployed; resume onto the same buffer with `--buffer <ADDRESS>`
from `solana program show --buffers`. If it must be abandoned, `solana program close --buffers`
returns the buffer rent.

Rehearsed 2026-09-21 on a local validator against the dumped mainnet bytes: the close without
`--bypass-warning` is refused by the CLI; with it, the full ProgramData rent came back; a deploy to
the closed id is refused with "has been closed, use a new Program Id"; the fresh deploy landed at
126,808 bytes with the dump's first 116,568 bytes hashing to the artifact.

## Redeployment record

Deployed to mainnet in slot `449085899`, verified 2026-09-21. This is the live bridge program.

| | |
|---|---|
| Program id | `4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea` |
| ProgramData address | `9T2y96UkxrFUJQhi4XtVyi3PeRQNtFME7Dy4jpY53bJ7` |
| Deploy signature | `2kqxQ4j6PpSGADRxDhr912j47M8CBz7qy1MW4aKNxHogLW5s1veWSTp8Q3g3jjofMtXHXGLXddEvg5mzCM7Rj5ms` |
| Preceded by | close of `2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ` (signature `2oEC4yDU…`, 0.58613548 SOL reclaimed; that program had exactly one transaction, its deploy, and was never invoked) |
| Authority | `FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy` — the deploying key; the custody note in the first record still applies |
| Data length | 126,808 bytes = artifact 116,568 + 10,240 headroom (`--max-len 126808`) |
| On-chain sha256 | `b6f54b0c2acab84cfca7cbdc37f5a1e4c30a69d48e06501abb6295b62b3deaff` over the first 116,568 bytes of the dump; the tail is zero padding |
| Source commit | `e1c7a20` (`min_out` + custody from the carrier slice) on `feat/exbe-599-execute-bridge`; the runbook commits that follow it change no code |
| Held in ProgramData | 0.64506348 SOL, recoverable via close |
| Actual cost | payer 0.415998257 → 1.002133737 after the reclaim → 0.355585499 after the deploy: 0.646548238 SOL net, of which 0.64506348 is rent |
| Buffers left open | none |

The next larger build fits without an extend up to 126,808 bytes; beyond that the loader's
10,240-byte extend minimum applies again.

## Pending upgrade — proportional floors (2026-10-02)

The two committed floors become rates of the deposit: `min_amount` → `min_in_rate` (the share of the
vault balance the carrier must take) and `min_out` → `min_out_rate` (the destination output it must
promise per raw unit taken), both fixed-point over `1e18` and compared cross-multiplied against the
vault balance read before any CPI (`src/bridge/ratio.rs`, `policy::bind`). A deposit above the quote
now buys a proportionally larger pull and promise instead of a surplus the executor routes. **Same
layouts** — 34-byte prefix, 137-byte refund payload, 189-byte preimage, domain `isv2` — but the two
words mean something else, so an address minted under the previous build would still derive here with
its floors misread. The no-live-v2-deposit precondition below therefore applies to this upgrade as it
did to EXBE-615. Wire vectors moved to schema `intent-factory-solana/v2-wire-vectors/3` with header
keys `minInRate` / `minOutRate`; the SDK copy must follow.

| | |
|---|---|
| Bridge-only build | 114,328 bytes, sha256 `f04c7ce3c4be643c7024a7a48f278dc743c8da24390d6650d1b68128647cc1da` |
| Full build | 141,024 bytes, sha256 `388d0953e928b92c5d63f1fa63cbadaa4fe223aba054c71947ddfd836a97944a` |
| Tests | 250 green on the full build (78 unit, 38 `execute_bridge`, 15 bridge proptests); 38/38 `execute_bridge` and 29/30 `refund_foreign_bridge` against the bridge-only ELF (the known variant-2 cross-version divergence) |
| Extend needed | none |

Rollout order as for EXBE-615: DB check → program upgrade → SDK/solver follow. Record slot, signature
and hash here after the upgrade.

## Pending upgrade — `execute_bridge` SPL-only (2026-10-01)

The current source removes the unreachable native-SOL source path from `execute_bridge` (variant 3): a
`from_program` that is not SPL Token / Token-2022 is refused `WrongTokenProgram` at step 3, before the CPI
section is read, and the header is a fixed five accounts. `refund_foreign_bridge`, the v1 instructions and
`helpers.rs` are byte-identical to the previous build. **Wire-compatible** with the deployed bytes — same
34-byte prefix, 137-byte refund payload, 189-byte preimage, same vectors — so there is no database
precondition; the one observable change is that a native header fails `Custom(2)` at step 3 instead of
`CarrierDataMismatch` after the CPI scan.

| | |
|---|---|
| Bridge-only build | 112,920 bytes, sha256 `57916263b572c7915c3d31d2f7e46024ffaaf814b5afed75ef2fd74c5ae16257` |
| Full build | 139,616 bytes, sha256 `6590ce9e1e9414d6071826d412a8ede4a8e43ba22978b4422b12b8bba5f850ef` |
| Tests | 232 green on the full build (69 unit, 32 `execute_bridge`); 32/32 `execute_bridge` and 29/30 `refund_foreign_bridge` against the bridge-only ELF (the known variant-2 cross-version divergence) |
| Extend needed | none |

In-place upgrade of the live bridge program with the bridge-only artifact; dump and hash the first 112,920
bytes against the table after deploying, and record slot, signature and hash here.

## Pending upgrade — EXBE-615: CarrierFacts split, no deadlines, hints and `amount_in` removed (2026-09-23)

The bytes deployed above read a **43-byte** `execute_bridge` prefix with a `hint_mask`, a
**145-byte** `refund_foreign_bridge` payload and a **197-byte** preimage, and compare the carrier's
deadlines against the clock. The current source (PR #4, commits `3ea469d`…) splits carrier decoding
from the generic policy (`CarrierFacts`, `policy::bind`), drops the deadline checks, and removes
`hint_mask`/hints and `amount_in` from both wires and from the preimage — **34-byte prefix, 137-byte
refund payload, 189-byte preimage**, domain still `isv2`. **The two encodings are wire-incompatible:**
sent to the deployed program, the first 8 bytes of `nonce` are read as `amount_in` and the head
misparses; every such mismatch fails `InvalidPda` before any CPI, funds untouched. The wire vectors
moved to schema `intent-factory-solana/v2-wire-vectors/2`, and the SDK copy in the monorepo must
follow (PR #398).

| | |
|---|---|
| Bridge-only build | 114,208 bytes, sha256 `2df8cb78d8574fe267c50c98fd56463f26429216701f177b69aa7fc3cb120c21` |
| Full build | 140,544 bytes, sha256 `b3cf77b42e423537e0b902fdd31ab242d4f6019e67dabb19a3c83f047de0f5cb` |
| Tests | 231 green on the full build; 30/30 `execute_bridge` and 29/30 `refund_foreign_bridge` against the bridge-only ELF (the one divergence is the documented variant-2 cross-version test) |
| Wrapped sponsored route | 1,115 B, 117 B of headroom (`measure-wrap.mjs`, 35-byte prefix) |
| Compute | 115,805 CU for the wrapped `open` under Mollusk (121,926 before) |
| Extend needed | none: the artifact is 12,600 B under the 126,808-byte account |

**Precondition — no live v2 deposit under the old encoding.** A PDA derived with the 197-byte
preimage is underivable by the new program and by the new SDK. Before upgrading, run against
production and any shared staging database:

```sql
SELECT b.account_address, b.validator, b.perpetual, f.status, f.expires_at, b.deposit_tx_hash
FROM bundles b JOIN bundle_fsm f USING (account_address, chain_id)
WHERE b.chain_id = 1151111081099710
  AND b.execution_mode = 'cross_chain_lifi_v1'
  AND (f.status NOT IN ('COMPLETED', 'REFUNDED') OR b.perpetual);
```

It must return no rows, and any returned address must hold zero lamports and zero tokens. A live row
is refunded with the current SDK and program first. Expected: none — the Solana cross-chain lane is
closed on `main` (`solanaSameChainOnlyPolicy`) and the drill rows are terminal.

The upgrade is in place, no extend: `solana program deploy target/deploy-bridge/intent_factory.so
--program-id 4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea --upgrade-authority <authority>` with the
authority `FWBFaryt…` paying, then dump and hash the first 114,208 bytes against the artifact.
Rollout order: DB check → program upgrade → monorepo PR #398 merge and service deploy. Either order
between the last two fails closed at `InvalidPda` before any `invoke_signed`; program-first keeps
the vectors and the deployed bytes in the order they were proven. Record slot, signature and hash
here after the upgrade.

## Facts for the first deployment (`2djkix1y…`, closed)

| | |
|---|---|
| Program id | `2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ` |
| Program keypair | `deploy-keys/intent_factory-bridge-keypair.json` (gitignored) |
| Deployer / fee payer | `FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy` (`~/.config/solana/id.json`) |
| Artifact | `target/deploy-bridge/intent_factory.so` |
| Size | 115,208 bytes (exact fit) |
| sha256 | `f96d0238267268cd8b8ec15cf6f1a4aaacc04e31cd3cf804e921d1fadc27b0d7` |
| ProgramData rent | 0.58613548 SOL at the current 5080 lamports/byte |
| Estimated total | ~0.588 SOL including fees |

The address was confirmed unoccupied on mainnet on 2026-09-21. **Back the program
keypair up offline before deploying** — it is the only thing that can ever
re-occupy this address if the program is closed.

### Upgrade authority — decide before running

Deploying without `--upgrade-authority` makes the **fee payer** the authority. For
`FWBFaryt…` that reinstates exactly the exposure the v1 program's authority
transfer was made to remove: its secret sits in `services/solver/.env`, so anyone
with that file could upgrade or close this program.

Either accept that for a program that holds only in-flight cross-chain deposits,
or hand the authority to the dedicated key immediately after deploying:

```bash
solana program set-upgrade-authority 4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea \
  --new-upgrade-authority 6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB \
  -u mainnet-beta
```

The checked form requires the incoming key to sign, which needs it restored from
1Password — but it needs no SOL of its own, since `FWBFaryt…` pays.

## Build

The v1 instruction set is a default-on cargo feature. Turning it off compiles the
bridge-only program; **no source file is edited or deleted**, so the audited files
stay byte-for-byte identical in both configurations.

```bash
cargo build-sbf -- --no-default-features
mkdir -p target/deploy-bridge
mv target/deploy/intent_factory.so target/deploy-bridge/intent_factory.so
shasum -a 256 target/deploy-bridge/intent_factory.so
```

**Both configurations write the same path**, `target/deploy/intent_factory.so`.
That is the one way to deploy the wrong binary, so move the artifact aside as
above and verify the sha256 against the table before every deploy.

Restore the full build with a plain `cargo build-sbf`; it returns to 140,544
bytes, sha256 `b3cf77b4…` (2026-09-23).

## Verify v1 is really absent

Run the suites against the bridge-only ELF rather than trusting the feature flag:

```bash
SBF_OUT_DIR=target/deploy-bridge cargo test --test execute_bridge          # 38 pass
SBF_OUT_DIR=target/deploy-bridge cargo test --test refund_foreign_bridge   # 29 pass, 1 known
SBF_OUT_DIR=target/deploy-bridge cargo test --test execute                 # must FAIL
```

Measured 2026-09-21: every `execute_bridge` test passes, the v1 happy paths stop
succeeding, and `refund_foreign_bridge` has exactly one expected divergence —
`a_v2_intent_is_not_reachable_by_variant_2` asserts `InvalidPda` but now gets
`InvalidInstructionData`, because variant 2 no longer exists. The property it
guards holds more strongly here, not less. The test is written for the full
build, where the whole suite is 231 green (2026-09-23), and is deliberately left alone.

## Pre-flight

```bash
solana address                       # FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy
solana balance -u mainnet-beta       # needs ~0.59 SOL
shasum -a 256 target/deploy-bridge/intent_factory.so
solana account SysvarRent111111111111111111111111111111111 -u mainnet-beta --output json
```

Re-read the rent sysvar: the cost table above assumes 5080 lamports/byte with an
exemption threshold of 1.0. At the older 6960 rate the rent would be 0.80305176
SOL, which still fits the balance but leaves far less headroom.

## Deploy

No `--final`, and no `--max-len`: the CLI then sizes ProgramData to exactly the
program length, which is the intended exact-fit sizing.

```bash
solana program deploy target/deploy-bridge/intent_factory.so \
  --program-id deploy-keys/intent_factory-bridge-keypair.json \
  -u mainnet-beta \
  --with-compute-unit-price 50000 \
  --use-rpc \
  --max-sign-attempts 30
```

If it stops partway nothing is deployed and no lamports are lost; resume onto the
same buffer rather than restarting:

```bash
solana program show --buffers -u mainnet-beta
solana program deploy target/deploy-bridge/intent_factory.so \
  --program-id deploy-keys/intent_factory-bridge-keypair.json \
  --buffer <BUFFER_ADDRESS> -u mainnet-beta --use-rpc
```

## Verify

```bash
solana program show 4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea -u mainnet-beta
solana program dump 4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea /tmp/onchain.so -u mainnet-beta
head -c 116568 /tmp/onchain.so | shasum -a 256
```

`Data Length` must read 126808, the first 116,568 bytes of the dump must hash to the artifact
(`b6f54b0c…`; the tail is zero padding), and `Authority`
must not read `none` — if it does, the rent is unrecoverable and the deploy has
to be redone at a new address.

Rehearsed on a local validator 2026-09-21: exact-fit at 115,208 bytes, authority
retained, dumped bytes byte-identical to the local artifact.

## Before the program is usable

The v2 deposit address depends on this program id twice over — it is the PDA's
own program, and the custody slot inside the `isv2` hash preimage. So every
cross-chain deposit address is specific to this deployment, and the services must
be told about it:

* `SOLANA_PROGRAM_ID` stays a single value in both `services/backend` and
  `services/solver` (decided 2026-09-22): production deploys the full build, so
  one id serves same-chain and cross-chain. For local cross-chain work point it at
  this deployment and accept that same-chain fails.
* The id is persisted per bundle as `bundles.validator`, so once a bundle is
  minted the program it was derived against travels with it; both refund paths
  read it back from the row.
* The TypeScript wiring landed with EXBE-600 (`feature/exbe-600-…` in the
  monorepo: SDK builders for variants 3 and 4, the v2 mint arm, both refund
  paths, the solver's `execute_bridge` emit). The lane itself stays gated until
  the EXBE-556 gate flip, sequenced after the full build is live.

## Rollback and reclaim

There is nothing to roll back to — this is a first deployment, so the rollback is
simply not routing traffic here. The program can be closed to reclaim its rent
once no intent PDA holds funds:

```bash
solana program close 4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea \
  --recipient FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy \
  -u mainnet-beta
```

Closing is permanent and the address can never be reused. Any intent PDA still
holding user funds becomes permanently inaccessible, so drain them first.
