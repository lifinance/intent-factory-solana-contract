# Deploy runbook — intent-factory (recoverable deployment)

The same source builds two programs, and the cross-chain instructions (variants `3`–`4`) can reach
mainnet through either. Both options are supported:

| Option | Build | Program | Effect |
| --- | --- | --- | --- |
| A | Full: variants `0`–`4` | Upgrade of the audited `CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz` | One program id serves both lanes; the deployed bytes stop matching the audited hash |
| B | Bridge-only: variants `3`–`4` | A separate program | The audited program keeps its audited bytes; the cross-chain lane has its own program id |

**The choice does not change the audit scope.** Both builds compile the same source for variants
`3`–`4`: `src/bridge/`, `src/instructions/execute_bridge.rs`, `src/instructions/refund_foreign_bridge.rs`,
error codes 19–35 and their dispatcher arms, plus their calls into the audited `src/helpers.rs`, which
is unchanged. That source is the scope of the second Pashov review (October 2026, one Informational
finding, acknowledged without a program change; tag `v2.0.0-audited` at `a5e3fd3`). Variants `0`–`2` are
covered by the first review, and their source is unchanged.

A v2 deposit address commits to the program id, so a bundle can only be executed or refunded by the
program it was minted against. The services read a single `SOLANA_PROGRAM_ID`, so under option B an
environment points it at the bridge program, where same-chain intents are refused; serving both lanes
in one environment under option B needs a separate cross-chain program id in the services.

The audited program's sections and the upgrade path below are option A;
[Option B](#option-b-the-bridge-only-program) covers the bridge-only program.

## Production deployments are frozen

Under either option, a production deployment ends with its upgrade authority removed:

```bash
solana program set-upgrade-authority <program id> --final --upgrade-authority <current authority keypair>
```

This is part of the program's security model. While an upgrade authority exists, its holder can replace
the code that signs for every funded intent PDA, so that key is a trust assumption on top of the code.
Once it is removed, depositors rely only on the deployed bytes, which must be the audited ones. The cost
is permanent: a fix or a carrier trust-root rotation ships as a new program at a new id, the ProgramData
rent is forfeited, and documented limitations can no longer be patched in place
(see [Freeze (planned)](#freeze-planned)).

## Builds

```bash
# full build: variants 0–4
cargo build-sbf && shasum -a 256 target/deploy/intent_factory.so

# bridge-only build: variants 3–4
cargo build-sbf -- --no-default-features
mkdir -p target/deploy-bridge
mv target/deploy/intent_factory.so target/deploy-bridge/intent_factory.so
shasum -a 256 target/deploy-bridge/intent_factory.so
```

| Build | Bytes | sha256 |
| --- | --- | --- |
| Audited v1, at `9c4b661` | 107,408 | `62fc710fedba17f7b115e1d2b399466d632c6226be1f7f8a989df68c0ef1320f` |
| Audited v1 source at `39e0536`, [verifiable build](#verifiable-build) | 107,408 | `48635b39eca8e393da4b00bc3ae888aa38a0183fa4cda296fb6020a687612e5b` |
| Full, at `d6bdc39` | 142,344 | `247bd5e157089723a12935b820f6b374f583e033feb9aae2c94e0fa9abc093c0` |
| Bridge-only, at `d6bdc39` | 115,648 | `762cc4cf918066e377b7632403855be5b2149e6a97c17da09aa55c8eabb9172c` |
| Full, at `a5e3fd3` (tags `v2.0.0-audited`, `v2.0.0-rc2`) | 139,448 | `ab80769d94541b81c9c30b14e53236dff45b74acb8a0e31231831b31e97da21f` |
| Bridge-only, at `a5e3fd3` (tags `v2.0.0-audited`, `v2.0.0-rc2`), [verifiable build](#verifiable-build) | 58,464 | `3af916951bc08dfb0d5c0fccdf5909f4990ace3a0bd6864a50c9435d11542e37` |

`a5e3fd3` is PR #5 (the sha256 syscall, one-carrier and slice-parsing simplification) squashed onto this
branch on 2026-10-21; its tree is identical to #5's head `2dd5269`, and a clean worktree of either commit
rebuilds both native artifacts byte-identical (verified 2026-10-21 with rustc 1.89.0 and platform-tools v1.52).

**Both configurations write the same path**, `target/deploy/intent_factory.so`, so move the
bridge-only artifact aside as above and check the sha256 before every deploy. The `v1` cargo feature
only compiles variants `0`–`2` in or out; no source file is edited.

Run the suites against the bridge-only ELF rather than trusting the flag:

```bash
SBF_OUT_DIR=target/deploy-bridge cargo test --test execute_bridge          # 59 pass
SBF_OUT_DIR=target/deploy-bridge cargo test --test refund_foreign_bridge   # 37 pass, 1 expected failure
SBF_OUT_DIR=target/deploy-bridge cargo test --test execute                 # must fail
```

The expected failure is `a_v2_intent_is_not_reachable_by_variant_2`: it asserts `InvalidPda`, and the
bridge-only ELF answers `InvalidInstructionData` because variant 2 is not compiled in. The test is
written for the full build, where the whole suite passes (268 tests at `2dd5269`; 298 at `d6bdc39`).

### Verifiable build

Both deployed programs are built in the pinned Docker image that OtterSec's verifier replays, so
anyone can rebuild them from the public repo and match the on-chain bytes. The commands below are the
bridge-only program's. A native build does not reproduce
those bytes: the macOS platform-tools embed a `/Users/runner/…` standard-library path where the Linux image
embeds `/home/runner/…`, which shifts 562 bytes. A native bridge-only build of `a5e3fd3` on macOS hashes
to `4fa9ba1f…`.

```bash
# the mount path must be absolute: solana-verify 0.5.2 strips every "." from a relative one
solana-verify build \
  -b solanafoundation/solana-verifiable-build@sha256:f6b78c98ddb1774af9cf1b5ca00ccff4dac002eded106b4d44560c2c6be4188d \
  --library-name intent_factory "$PWD" -- --no-default-features
shasum -a 256 target/deploy/intent_factory.so          # 3af91695… at a5e3fd3
solana-verify get-executable-hash target/deploy/intent_factory.so   # 0b6156b4… at a5e3fd3
```

The image is Agave 3.1.14 with platform-tools v1.52, the same toolchain as a native build. `solana-verify`
hashes the program with trailing zero bytes stripped, so its hash differs from `shasum`; compare like with like.
Run the suites above against this ELF with `SBF_OUT_DIR=target/deploy` before deploying it.

The audited program is built the same way from `39e0536` (tag `v1.0.0-deployed`), without the trailing
`-- --no-default-features` because that commit has no `v1` feature: 107,408 bytes, sha256 `48635b39…`,
`solana-verify` hash `c9c77ac22e9ec2826bb582e8994984aa88ee2a23a5f1166f075a4d6205c9690e`. The native macOS
build of that commit is the audited `62fc710f…`; 289 bytes differ, for the same reason.

## The audited program, `CfNgJS…`

Exact-fit deployment that retains an upgrade authority, so the rent can be
reclaimed later via `solana program close`.

## Facts for this deployment

| | |
|---|---|
| Program id | `CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz` |
| Program keypair | `deploy-keys/intent_factory-v2-keypair.json` (gitignored) |
| Upgrade authority | `6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB` (1Password; see Authority transfer) |
| Artifact | `target/deploy/intent_factory.so` |
| Size | 107,408 bytes |
| sha256 | `62fc710fedba17f7b115e1d2b399466d632c6226be1f7f8a989df68c0ef1320f` |
| Cost | ~0.7505 SOL (0.74990520 rent + ~0.0006 fees) |
| Recoverable on close | 0.74876376 SOL at deploy; 0.54651148 SOL since the 2026-11-23 upgrade |

The previous program `C7C5fc8hzgCgALKcvKP9sCp2vmDBAPdTQ7L9NeVuMPoH` is immutable
(`Authority: none`) and its 0.73818456 SOL is permanently locked. That is the
mistake this runbook exists to avoid repeating.

## Deployment record

Deployed to mainnet in slot `440095082`, verified 2026-08-18.

| | |
|---|---|
| Program id | `CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz` |
| ProgramData address | `EYRV5zVK9qnd6trUcEBNoupKoWJxiGbbtnuFtF3YUXBF` |
| Authority at deploy | `FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy` (superseded 2026-09-03 — see Authority transfer) |
| Data length | 107,408 bytes (exact fit) |
| On-chain sha256 | `62fc710f…1320f`, byte-identical to the local build |
| Source commit | `39e053627dff8f4f038949c4e7a968b601bf527b` (`refactor: update refund memo`), tag `v1.0.0-deployed` |
| Branch at deploy | `fix/L02-memo-token-refunds` (left untouched as the audited reference) |
| Merged to | cherry-picked onto `feat/add-intent-factory-program` (now `main`) and squash-merged via PR #2 (`22b859d`); rebuilds byte-identical |
| Reproducible | clean build of that commit yields the same sha256 |
| Actual cost | 0.750500498 SOL |
| Upgraded in place | slot `472991607`, 2026-11-23 15:23:56 UTC, signature `wtEzzt5jGFEDkAMW1oqsjn5rGQWp88nBJGEewU7JKyWwhJhdNThMHAVeDTMntKAdGZ53CV3fKEKSeud5rzpqhYQ`, from the native build to the [verifiable build](#verifiable-build) of the same commit; same size, so no extend |
| Bytes since the upgrade | 107,408 bytes, sha256 `48635b39eca8e393da4b00bc3ae888aa38a0183fa4cda296fb6020a687612e5b`, dump byte-identical on 2026-12-14 |
| Verified build | [OtterSec, verified 2026-11-23](https://verify.osec.io/status/CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz) against `39e0536`: on-chain and rebuilt hash `c9c77ac22e9ec2826bb582e8994984aa88ee2a23a5f1166f075a4d6205c9690e`; verify PDA `7qChqTPtp8fUw2bv7jSr9LXr7YY19162Cx8ai2mjJaM6`, signed by the upgrade authority |
| Held in ProgramData | 0.54651148 SOL, recoverable via close (0.74876376 SOL before the upgrade) |

The predecessor `C7C5fc8hzgCgALKcvKP9sCp2vmDBAPdTQ7L9NeVuMPoH` remains live and
immutable. It still serves the pre-fix refund path, so route traffic to the new
program id before relying on the memo-refund behaviour.

## Authority transfer

Moved off the hot operational key. `FWBFaryt…` is also the fleet executor, whose
secret sits in `services/solver/.env`, so anyone with that file could upgrade the
program. The new authority is a dedicated key held in 1Password only.

| | |
|---|---|
| New authority | `6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB` |
| Previous authority | `FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy` (no upgrade power; still the executor) |
| Instruction | `setAuthorityChecked` — requires the incoming authority to sign, so no `--skip-new-upgrade-authority-signer-check` was used |
| Signers | `FWBFaryt…` (fee payer + old authority) and `6kSVPt33…` (new authority) |
| Slot | `443943473`, 2026-09-03 10:02:51 UTC |
| Signature | `4Q7qsvJDt96muHAu7ab6HRBSDSkditiJY6DmWUXqA9pts7VM1rH5kRstsr8ASPXoMiexyXvfckTdXZyNjMxANnoQ` |
| Fee | 10,000 lamports |
| Code | untouched by the transfer — `Last Deployed In Slot` stayed `440095082`, sha256 unchanged |

Three transactions have touched ProgramData — the deploy, this authority change,
and the 2026-11-23 upgrade to the verifiable build of the same commit — which is
the full audit trail:

```bash
solana program show CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz -u mainnet-beta
```

## Pre-flight

```bash
cargo build-sbf && shasum -a 256 target/deploy/intent_factory.so
SBF_OUT_DIR=target/deploy cargo test
solana balance -u mainnet-beta
```

Balance must exceed 0.7505 SOL. Confirm the sha256 matches the table above.
For an **upgrade** rather than a first deploy, read the upgrade path below
first: the authority signs and pays the extend, and it currently holds nothing.

Any upgrade now needs the authority key restored from 1Password to a local file
first, since it is deliberately not kept on disk:

```bash
umask 077; cat > /tmp/upgrade-authority.json   # paste the keypair JSON, then Ctrl+D
solana-keygen verify 6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB /tmp/upgrade-authority.json
```

Assert it resolves to the intended wallet before deploying. A wrong authority
here is the failure mode that makes the rent unrecoverable.

```bash
[ "$(solana address -k /tmp/upgrade-authority.json)" = "6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB" ] \
  && echo "authority OK" || echo "AUTHORITY MISMATCH - DO NOT DEPLOY"
```

Remove it with `rm -P /tmp/upgrade-authority.json` when done — `/tmp` is
world-readable on macOS.

## Option A: upgrade path — read before any upgrade

Three facts make an upgrade different from the initial deploy. All three were
verified 2026-09-21 against `solana-cli 3.1.14` and live mainnet.

### 1. `extend` is signed and paid by the upgrade authority

`ExtendProgram` is not permissionless in this CLI: `solana program extend` has no
`--authority` option, so the `-k` signer *is* the authority and also pays. Signing with anything else fails before
the network is reached:

```text
Error: Upgrade authority <program authority> does not match <signer>
```

Consequence: restore the 1Password key **before the extend**, not just before the
deploy — and **that key must hold SOL**. As of 2026-09-21
`6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB` holds **0 SOL**. Fund it first.

The loader also refuses any extend smaller than **10,240 bytes** unless it reaches the maximum
account size (mainnet, 2026-09-21: "ExtendProgram requires a minimum of 10240 additional bytes").
`solana program deploy`'s auto-extend on upgrade requests exactly the delta, so it fails the same
way; extend manually by `max(delta, 10240)` first. The local validator does not enforce the floor,
so a rehearsal cannot catch it. The full build's delta (34,936) clears it on its own.

### 2. Mainnet rent is 5080 lamports/byte, not the 6960 in force at deploy

```bash
solana account SysvarRent111111111111111111111111111111111 -u mainnet-beta --output json
```

Mainnet reads `lamports_per_byte_year = 5080`, `exemption_threshold = 1.0`.
`solana-test-validator` still genesis-defaults to 6960, so **a local rehearsal
over-states rent** — trust the sysvar, not the rehearsal.

ProgramData holds 0.74876376 SOL, funded at the old rate, while the full build's
142,344 bytes need only 0.72398636 SOL at the current one. So the extend needs **no
rent top-up**, just the fee. The upgrade then normalizes ProgramData to the current
minimum and spills the excess to the fee payer, ending at 0.72398636 SOL with
about 0.0248 SOL returned. Re-read the sysvar before running: if the rate moves
back up, the top-up reaches 0.24315456 SOL and the authority must cover it.

### 3. The fee payer funds a full-size buffer transiently

`solana program deploy` writes to a buffer that must be rent-exempt at the new
program size — 0.72394572 SOL at the current rate — refunded to the spill account
when the upgrade lands. The fee payer must hold that much even though the net
cost is only fees.

### Sequence

```bash
DEPLOYED=$(solana program show CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz \
  -u mainnet-beta | awk '/Data Length/{print $3}')
NEW=$(stat -f%z target/deploy/intent_factory.so)   # Linux: stat -c%s
EXTRA=$(( NEW - DEPLOYED ))
echo "extending by $EXTRA bytes"

solana program extend CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz "$EXTRA" \
  -k /tmp/upgrade-authority.json -u mainnet-beta
```

Then the deploy below, where `-k` is the fee payer and the authority signs
separately. `extend` cannot shrink an account, so an oversized extend is
permanent — it costs rent, not correctness, but the exact-fit property is gone.

**Full build at `d6bdc39`:** 142,344 bytes, `EXTRA = 34936`, sha256
`247bd5e157089723a12935b820f6b374f583e033feb9aae2c94e0fa9abc093c0`. Re-measure
rather than reusing those numbers; they move with every build.

### Rehearsal on a local validator

The whole sequence rehearses locally in about a minute, and this is what caught
the signer requirement in point 1. Mind the rent caveat in point 2.

```bash
solana-test-validator --ledger /tmp/rehearsal/ledger --reset --quiet &
U="-u http://127.0.0.1:8899"
# fresh payer / authority / program keypairs, airdrop both, then:
solana program deploy <audited 107408-byte artifact> --program-id prog.json \
  --upgrade-authority authority.json -k payer.json $U
solana program extend <PROG> 34936 -k authority.json $U
solana program deploy target/deploy/intent_factory.so --program-id <PROG> \
  --upgrade-authority authority.json -k payer.json $U \
  --with-compute-unit-price 50000 --use-rpc --max-sign-attempts 30
solana program dump <PROG> onchain.so $U && shasum -a 256 onchain.so
```

At the validator's 6960 rate the extend costs `EXTRA × 6960` lamports plus the
fee (0.24315456 SOL for the full build); the upgrade costs the payer only fees,
with the buffer rent returned. Confirm that the dumped bytes equal the local
artifact and that the authority survived unchanged.

The audited 107,408-byte artifact rebuilds from `9c4b661` and still hashes
`62fc710fedba17f7b115e1d2b399466d632c6226be1f7f8a989df68c0ef1320f`, verified
2026-09-21. It is the rehearsal input. Since 2026-11-23 the deployed bytes are the
verifiable build (`48635b39…`), which is the rollback artifact for an upgrade made
from now on.

## Deploy

Note the absence of `--final`. Adding it makes the program immutable and burns
the rent permanently.

```bash
solana program deploy target/deploy/intent_factory.so \
  --program-id CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz \
  --upgrade-authority /tmp/upgrade-authority.json \
  -u mainnet-beta \
  --with-compute-unit-price 50000 \
  --use-rpc \
  --max-sign-attempts 30
```

`--max-len` is deliberately omitted: the CLI defaults to the exact program
length, which is the requested exact-fit sizing. On an **upgrade** the length is
whatever the ProgramData account already has, so run `solana program extend`
first (above) whenever the new build is larger.

### Why one command still sends ~110 transactions

Solana caps a transaction at 1232 bytes and the program is 107,408 bytes, so
the bytes are written to a buffer roughly 1 KB at a time. This is a protocol
constraint with no single-transaction alternative on any loader.

The buffer is inert while it fills: not executable, not callable, invisible to
callers. The program becomes live in one atomic `DeployWithMaxDataLen`
transaction at the end. There is no on-chain state where a partially written
program is reachable.

`--use-rpc` routes writes through the configured RPC instead of validator TPUs,
which is more reliable on public endpoints. `--max-sign-attempts 30` raises the
blockhash-expiry retry rounds so a slow patch does not abort the run. If it
still stops partway, nothing is deployed and no lamports are lost - resume onto
the same buffer rather than restarting:

```bash
solana program show --buffers -u mainnet-beta
solana program deploy target/deploy/intent_factory.so \
  --program-id CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz \
  --buffer <BUFFER_ADDRESS> \
  --upgrade-authority /tmp/upgrade-authority.json \
  -u mainnet-beta --use-rpc
```

## Verify

```bash
solana program show CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz -u mainnet-beta
```

`Authority` must read `6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB`.
If it reads `none`, the funds are unrecoverable and the deploy must be redone
at a new address.

## Reclaim the SOL

Closing is permanent and the program id can never be reused.

```bash
solana program close CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz \
  --recipient FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy \
  --authority /tmp/upgrade-authority.json \
  -u mainnet-beta
```

Returns 0.74876376 SOL. Any intent PDAs still holding user funds become
permanently inaccessible once the program is closed, so drain them first.

## If a deploy fails partway

A failed deploy strands a buffer account holding ~0.7487 SOL. It is not lost.

```bash
solana program show --buffers -u mainnet-beta
solana program close --buffers --recipient FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy -u mainnet-beta
```

To resume instead of abandoning, redeploy with `--buffer <BUFFER_ADDRESS>`.

## Key custody

`6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB` is the upgrade authority: the only
key that can ship fixes, freeze the program, or reclaim the rent. Losing it
converts this deployment into the same locked state as the previous one.

Held in 1Password only — both the keypair and its seed phrase — and not kept on
disk. Both recovery paths were verified to reproduce the pubkey before the
transfer. Restore it per Pre-flight when an upgrade is needed, and delete the
local copy afterwards. More than one person should be able to reach that vault
item, or an emergency upgrade has a single point of failure.

`~/.config/solana/id.json` (`FWBFaryt…`) is **no longer** the upgrade authority.
It remains the fleet executor and fee payer.

`deploy-keys/intent_factory-v2-keypair.json` is only needed for the initial
deploy and has no authority afterwards — upgrades are authorised solely by the
upgrade authority, and `--program-id` takes the address. Its one residual
capability is re-occupying this address if the program were ever closed, so keep
one offline backup and do not share it with the authority holder. It becomes
inert once the program is frozen, since freezing makes `close` impossible.

## Freeze (planned)

Freezing is `--final` instead of `--new-upgrade-authority`, signed by the current
authority. It is irreversible and **forfeits the 0.54651148 SOL permanently**,
since `close` requires an authority — the same outcome as `C7C5…MPoH`, chosen
deliberately rather than by accident. It also makes two documented limitations
permanent: audit L-01 (fee-bearing Token-2022 mints) and `TransferHook` mints
with a hook program set. Rehearse on devnet first.

## After an upgrade

* Update the **Deployment record** above with a new row: slot, source commit,
  branch, data length, on-chain sha256, actual cost.
* Update `README.md` — the `Audit and deployed program` table still describes the
  audited 107,408-byte binary, which is no longer what is deployed. The audited
  hash stays as the audit reference; the deployed-binary row changes.
* State plainly that the deployed program no longer matches the audited build.
  The additions are audited-file-preserving and test-pinned, but the hash
  equality that the audit record leaned on is gone once variants 3-4 are live.

## Option B: the bridge-only program

### Live deployment

| | |
|---|---|
| Program id | `B7HuaQfzmZJNbysz5dceFpRbeJSx9Uwni9MSyYoJms4P` |
| ProgramData address | `DkHWkPUHWaoujVKxiUwrFVamnJqSW6vTMgD7de972LNm` |
| Deployed | slot `459261788`, 2026-10-20 14:23:15 UTC, signature `fXzxMfhkWBfc7CLr14eRSMVaaUKWgbfFgg6gBBkzBUNRKZXdpxgZAhFytADDetavvcF7QRQhCgQTLo5d3VbT6zv` |
| Upgraded in place | slot `470619011`, 2026-11-17 17:33:48 UTC, signature `j3FCAsXCsoAwibH7mmNvWLiPd8EUgn9NCvMh9xoin8xqzv4Tbzav9ErfqQmDTYfyAKEaD596q6zqauZhh59AAFk`, from the native macOS build of the same commit (`4fa9ba1f…`) to the verifiable one; same size, so no extend |
| Bytes | the [verifiable build](#verifiable-build) of `a5e3fd3` (tags `v2.0.0-audited` and `v2.0.0-rc2`, tree-identical to `2dd5269`), bridge-only: 58,464 bytes, sha256 `3af916951bc08dfb0d5c0fccdf5909f4990ace3a0bd6864a50c9435d11542e37`, exact fit, dump byte-identical on 2026-11-17 |
| Verified build | [OtterSec, verified 2026-11-17 and again 2026-11-23](https://verify.osec.io/status/B7HuaQfzmZJNbysz5dceFpRbeJSx9Uwni9MSyYoJms4P) against `a5e3fd3`: on-chain and rebuilt hash `0b6156b4a46a72f0fa52f1adc5cd9d41a52dd98312dddfe36ebbf3e3c26eb9bd`; verify PDA `6SusfJ1ytHm5x7Abwx5XQApUjganDeyv8TDR1miQuDiQ`, signed by the upgrade authority (the first PDA, `3i2RHv854L19gBWTiQH9oCKw5bAennhe1rogpz6Z591j`, was signed by the previous authority and is closed) |
| Upgrade authority | `6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB` since 2026-11-23 (see [Bridge program authority](#bridge-program-authority)) |
| Program keypair | `deploy-keys/intent_factory-bridge-7-keypair.json` (gitignored) |
| Held in ProgramData | 0.29787596 SOL at 5080 lamports per byte, recoverable via close |

It replaced `6Umca78X9UUbNzuAikZXE8p5vwFMvpMdfZ1nLFrsXyMs`, the bridge-only build of `d6bdc39` (115,648
bytes, `762cc4cf…`, slot `454334439`, ProgramData `7QSG3WpGJ6RQ5SMSmdcfjJPszx2Y5irDHaNJDxiDwPS4`), closed in
slot `459261343` (2026-10-20 14:21:37 UTC, signature
`39xDwwKo7F1XudYGTTUZMRXajNZBsU4qaHKiWDrQZ1wNbg7J8BCV9Ykdnm4umxeqfr8ZpkAJiqdvDdRtQBTow2df`) after the five
bundles minted against it (two `COMPLETED`, three unfunded `EXPIRED`) were confirmed to hold no lamports and
no token account. `6Umca78X…` had itself replaced
`5fXnAjoWPjxoJH7DXvu8ZoBn1tGqrVKqm2CGN6yzLAZh`, the bridge-only build of `7654c75`, closed in slot
`454333668` (signature `cCoc45rmWNjPEww2bctkENPWD1zR7FR9DXiUDdbbjraCjHRsGqLoqseQERKAaQsuRJuM8fBaL3FVx4KVkWR6z4r`).

### Deploy a bridge-only program

```bash
# a new program keypair; back it up, and its seed phrase, offline before deploying
solana-keygen new -o deploy-keys/intent_factory-bridge-<n>-keypair.json

# no --final; without --max-len the account is sized exactly to the artifact
solana program deploy target/deploy-bridge/intent_factory.so \
  --program-id deploy-keys/intent_factory-bridge-<n>-keypair.json \
  -u <paid-rpc-url> \
  --with-compute-unit-price 50000 \
  --use-rpc \
  --max-sign-attempts 30
```

The fee payer funds the ProgramData rent, about 0.59 SOL for this artifact at 5080 lamports per byte,
and becomes the upgrade authority unless `--upgrade-authority` is passed. Use a paid RPC: the public
endpoint does not reliably land the buffer writes.

If the deploy stops partway, nothing is deployed and the buffer keeps its writes and its rent. The
failure output prints a seed phrase for the buffer's keypair; recover it and resume onto the same
buffer:

```bash
# the pubkey it reports must be the buffer address from the failure output, not the program id
solana-keygen recover -o deploy-keys/buffer-<first 6 chars>-keypair.json

solana program deploy target/deploy-bridge/intent_factory.so \
  --program-id deploy-keys/intent_factory-bridge-<n>-keypair.json \
  --buffer deploy-keys/buffer-<first 6 chars>-keypair.json \
  -u <paid-rpc-url> --with-compute-unit-price 50000 --use-rpc --max-sign-attempts 30
```

To abandon it instead, `solana program close --buffers -u <paid-rpc-url>` returns the buffer rent.

### Upgrade a bridge-only program in place

A later bridge-only build deploys onto the same program id with `--program-id <program id>`. The
account is exact fit, so a larger build needs `solana program extend <program id> <max(delta, 10240)>`
first, signed and paid by the authority (see
[point 1](#1-extend-is-signed-and-paid-by-the-upgrade-authority)), and the payer must fund a full-size
buffer until the upgrade lands.

Deploy the [verifiable build](#verifiable-build), never a native one, and re-verify after the upgrade
lands: the verify PDA records the deployed slot, so an upgrade leaves the program unverified until it is
re-uploaded.

### Verify a bridge-only deployment

```bash
solana program show <program id> -u mainnet-beta
solana program dump <program id> /tmp/onchain.so -u mainnet-beta
head -c <artifact bytes> /tmp/onchain.so | shasum -a 256
```

The hash must equal the artifact's; an exact-fit account dumps the artifact alone, and an extended one
is zero-padded after it. `Authority` must not read `none`, or the program can never be upgraded or
closed.

To publish the verification, the upgrade authority uploads the verify PDA and OtterSec rebuilds the
program from the public repo. `verify-from-repo` first rebuilds locally and refuses to upload on a hash
mismatch:

```bash
solana-verify verify-from-repo -u <paid-rpc-url> -k <upgrade authority keypair> \
  --program-id <program id> --commit-hash <full commit hash> --library-name intent_factory \
  -b solanafoundation/solana-verifiable-build@sha256:f6b78c98ddb1774af9cf1b5ca00ccff4dac002eded106b4d44560c2c6be4188d \
  https://github.com/lifinance/intent-factory-solana-contract -- --no-default-features
solana-verify remote submit-job -u <paid-rpc-url> --program-id <program id> --uploader <upgrade authority>
```

The status is public at `https://verify.osec.io/status/<program id>`.

### Close a bridge-only program

Closing returns the ProgramData rent and is permanent: the id can never be redeployed, and any intent
PDA still holding funds becomes unreachable, because only this program can sign for it. List every
bundle minted against it first:

```sql
SELECT b.account_address, f.status, b.perpetual, b.deposit_tx_hash
FROM bundles b JOIN bundle_fsm f USING (account_address, chain_id)
WHERE b.validator = '<program id>';
```

Every returned address must hold zero lamports and no token account; recover anything left through
`refund_foreign_bridge`. Then:

```bash
# the CLI refuses without --bypass-warning
solana program close <program id> \
  --recipient FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy \
  --bypass-warning -u <paid-rpc-url>
```

### Bridge program authority

Moved off the fleet executor on 2026-11-23, as the audited program's was
(see [Authority transfer](#authority-transfer)). `FWBFaryt…` deployed the bridge program and its secret
sits in `services/solver/.env`, so anyone with that file could upgrade or close it.

| | |
|---|---|
| New authority | `6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB`, the audited program's authority (1Password only) |
| Previous authority | `FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy` (no upgrade power; still the executor) |
| Instruction | the checked form, which requires the incoming authority to sign |
| Slot | `472986938`, 2026-11-23 15:07:14 UTC |
| Signature | `3AQxbtDzyJL6E5y6idjGpvxad8StkJku6Upbu1r5QAiE9wFveNhM1iZ1wz5PXit878QmoVTGRBsF1EKfMH8h6ceH` |
| Code | untouched by the transfer: `Last Deployed In Slot` is still `470619011` |

The verify PDA is keyed by its signer, so the new authority uploaded its own and resubmitted the OtterSec
job, and the previous authority's PDA was closed. The key is interim: a production bridge program ends
frozen (see [Production deployments are frozen](#production-deployments-are-frozen)).

## Changing what a v2 address commits to

Under either option, a build that changes a v2 wire layout, or what a committed word means, makes an
address minted under the previous build underivable or misread. Before deploying such a build, confirm
that no live v2 deposit exists against the program being changed:

```sql
SELECT b.account_address, b.perpetual, f.status, f.expires_at, b.deposit_tx_hash
FROM bundles b JOIN bundle_fsm f USING (account_address, chain_id)
WHERE b.chain_id = 1151111081099710
  AND b.execution_mode = 'cross_chain_lifi_v1'
  AND b.validator = '<program id>'
  AND (f.status NOT IN ('COMPLETED', 'REFUNDED') OR b.perpetual);
```

It must return no rows, and any returned address must hold zero lamports and no token account; refund
a live row through `refund_foreign_bridge` first. Then roll out in this order: DB check, program,
services. Either order between the last two fails closed at `InvalidPda` before any `invoke_signed`.
