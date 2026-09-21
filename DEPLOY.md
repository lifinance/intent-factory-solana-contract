# Deploy runbook — intent-factory (recoverable deployment)

> This file covers the **v1 same-chain program**
> `CfNgJSbDHZ3z3ooywTJ9wCg3pmUMRkHURpegbFScLWbz`. The cross-chain instructions
> (variants 3 and 4) ship as a **separate program** instead of an upgrade, so this
> one keeps its audited bytes — see [`DEPLOY-BRIDGE.md`](./DEPLOY-BRIDGE.md). The
> upgrade path below stays documented for a future v1 change.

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
| Recoverable on close | 0.74876376 SOL |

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
| Source commit | `39e053627dff8f4f038949c4e7a968b601bf527b` (`refactor: update refund memo`) |
| Branch at deploy | `fix/L02-memo-token-refunds` (left untouched as the audited reference) |
| Merged to | `feat/add-intent-factory-program` via PR #2 (`22b859d`); rebuilds byte-identical |
| Reproducible | clean build of that commit yields the same sha256 |
| Actual cost | 0.750500498 SOL |
| Held in ProgramData | 0.74876376 SOL, recoverable via close |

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
| Code | untouched — `Last Deployed In Slot` still `440095082`, sha256 unchanged |

The program has never been upgraded. Exactly two transactions have ever touched
ProgramData — the deploy and this authority change — which is the full audit
trail:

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

## Upgrade path — read before any upgrade

Three facts make an upgrade different from the initial deploy. All three were
verified 2026-09-21 against `solana-cli 3.1.14` and live mainnet.

### 1. `extend` is signed and paid by the upgrade authority

An earlier revision of this file called `ExtendProgram` permissionless. It is not,
in this CLI: `solana program extend` has no `--authority` option, so the `-k`
signer *is* the authority and also pays. Signing with anything else fails before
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
so a rehearsal cannot catch it. This deployment's delta (34,136) clears it on its own.

### 2. Mainnet rent is 5080 lamports/byte, not the 6960 in force at deploy

```bash
solana account SysvarRent111111111111111111111111111111111 -u mainnet-beta --output json
```

Mainnet reads `lamports_per_byte_year = 5080`, `exemption_threshold = 1.0`.
`solana-test-validator` still genesis-defaults to 6960, so **a local rehearsal
over-states rent** — trust the sysvar, not the rehearsal.

ProgramData holds 0.74876376 SOL, funded at the old rate, while 141,544 bytes
need only 0.71992236 SOL at the current one. So the extend needs **no rent
top-up**, just the fee. The upgrade then normalizes ProgramData to the current
minimum and spills the excess to the fee payer, ending at 0.71992236 SOL with
about 0.0288 SOL returned. Re-read the sysvar before running: if the rate moves
back up, the top-up reaches 0.23758656 SOL and the authority must cover it.

### 3. The fee payer funds a full-size buffer transiently

`solana program deploy` writes to a buffer that must be rent-exempt at the new
program size — 0.71988172 SOL at the current rate — refunded to the spill account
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

**Current build (variants 3-4):** 141,544 bytes, `EXTRA = 34136`, sha256
`9180ab0d67490e0e21aab07a33f99b18b921228bea3b3b1a180a74a34cf972d7`. Re-measure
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
solana program extend <PROG> 34136 -k authority.json $U
solana program deploy target/deploy/intent_factory.so --program-id <PROG> \
  --upgrade-authority authority.json -k payer.json $U \
  --with-compute-unit-price 50000 --use-rpc --max-sign-attempts 30
solana program dump <PROG> onchain.so $U && shasum -a 256 onchain.so
```

Measured 2026-09-21: extend cost 0.23759156 SOL at the validator's 6960 rate;
the upgrade cost the payer 0.001682251 SOL, fees only, with the buffer rent
returned; the dumped bytes were byte-identical to the local artifact; the
authority survived unchanged.

The audited 107,408-byte artifact rebuilds from `9c4b661` and still hashes
`62fc710fedba17f7b115e1d2b399466d632c6226be1f7f8a989df68c0ef1320f`, verified
2026-09-21. It is both the rehearsal input and the rollback artifact.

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
authority. It is irreversible and **forfeits the 0.74876376 SOL permanently**,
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
