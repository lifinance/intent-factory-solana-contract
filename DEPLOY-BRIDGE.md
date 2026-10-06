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

The cost is a second program id to configure and a second rent balance. None of the
deployments below touched the v1 program: on 2026-10-06 it still reports
`Last Deployed In Slot: 440095082`, 107,408 bytes, authority `6kSVPt33…`, and its dump
hashes to the audited `62fc710f…1320f`.

**One id on the TypeScript side.** The services key on a single `SOLANA_PROGRAM_ID` for
both lanes, and production will run the **full build** (variants 0–4) under that one id.
This bridge-only deployment serves cross-chain development and proving: point
`SOLANA_PROGRAM_ID` at the live program below and same-chain flows fail, by design.

## Live deployment

Deployed to mainnet in slot `453842501` (2026-10-06 08:05:22 UTC) and verified by dump the
same day.

| | |
|---|---|
| Program id | `5fXnAjoWPjxoJH7DXvu8ZoBn1tGqrVKqm2CGN6yzLAZh` |
| ProgramData address | `DDdxaqNsP1HJwa4GxYbi5hCm7BGZzj7J5eAZmEMyXe5w` |
| Deploy signature | `uRdNdP7xKLe6GpHu4pG3whP4AVAFansb5CK2mM32dTE8EqLed7VZecVV2PCwzQ9zQBLpwKauYirAL4zSQBAnwBD` |
| Source | `2ba5bf8` on `feat/exbe-599-execute-bridge`, built with `cargo build-sbf -- --no-default-features` |
| Data length | 115,264 bytes, exact fit (deployed without `--max-len`) |
| On-chain sha256 | `226225c68fa939eec3e0f78ac390a8c59c4be6d48143ae7e194c6f339a6385a4`, byte-identical to the local artifact over the full length |
| Wire | 34-byte `execute_bridge` prefix, 137-byte `refund_foreign_bridge` payload, 189-byte `isv2` preimage; wire vectors schema `intent-factory-solana/v2-wire-vectors/3` |
| Upgrade authority | `FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy`, the deploying key — an open decision, see **Upgrade authority** below |
| Program keypair | `deploy-keys/intent_factory-bridge-5-keypair.json` (gitignored) |
| Held in ProgramData | 0.58641996 SOL, recoverable via close |
| Buffers left open | none |
| First use | a funded drill on 2026-10-06, 6 USDC on Solana to USDC on Arbitrum through lifiIntents: `execute_bridge` `3dn2pp8DhQVR7MX9u2d5yi974vXKzkrPRfwsgTEPt1fSHJceYA33wdRPUdzYNt27jWVvQsYG8eSxVmdb9GqoGTQx` (slot 453852532, 138,183 CU, five CPI blocks). The carrier took 5,886,252 against a required 5,840,848 and promised 5,776,914 against a required 5,776,820; the recipient received 5,776,914 in `0x37d0c83bdf9b5fe009ab7b86dec12038dc17f44ab4e1ba4cfcaade82400cc093` |

## Current build

| | |
|---|---|
| Commit | `2ba5bf8`: proportional floors (`min_in_rate`, `min_out_rate`) and the lifiIntents trust-root pins |
| Bridge-only build | 115,264 bytes, sha256 `226225c68fa939eec3e0f78ac390a8c59c4be6d48143ae7e194c6f339a6385a4` (the live bytes) |
| Full build | 141,960 bytes, sha256 `e494a25979aa918886429d452ba174d0fb9dfff947e47bd373e868127c6c88e5` |
| Tests | 254 green on the full build (80 unit, 40 `execute_bridge`, 15 bridge proptests); against the bridge-only ELF, 40/40 `execute_bridge` and 29/30 `refund_foreign_bridge`, the one being the known variant-2 cross-version test below |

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
above and verify the sha256 against **Current build** before every deploy.

Restore the full build with a plain `cargo build-sbf`; at `2ba5bf8` it returns to
141,960 bytes, sha256 `e494a259…`.

## Verify v1 is really absent

Run the suites against the bridge-only ELF rather than trusting the feature flag:

```bash
SBF_OUT_DIR=target/deploy-bridge cargo test --test execute_bridge          # 40 pass
SBF_OUT_DIR=target/deploy-bridge cargo test --test refund_foreign_bridge   # 29 pass, 1 known
SBF_OUT_DIR=target/deploy-bridge cargo test --test execute                 # must FAIL
```

Every `execute_bridge` test passes, the v1 happy paths stop succeeding, and
`refund_foreign_bridge` has exactly one expected divergence —
`a_v2_intent_is_not_reachable_by_variant_2` asserts `InvalidPda` but gets
`InvalidInstructionData`, because variant 2 is not compiled in. The property it
guards holds more strongly here, not less. The test is written for the full build,
where the whole suite is 254 green, and is deliberately left alone.

**Dispatch is not separately re-tested on chain.** The deployed bytes are
byte-identical to the artifact these suites ran against, and byte equality carries
the result to mainnet.

## Upgrade in place or deploy fresh

Every v2 deposit address commits to the program id twice — as the PDA's program and as
the custody slot inside the `isv2` preimage — so a fresh deploy moves every future
deposit address, and the services' `SOLANA_PROGRAM_ID` with it, while an upgrade keeps
them. Decide with three facts:

* **Does the change touch what the address commits to?** A new wire layout, or a new
  meaning for a committed word, makes an address minted under the old build
  underivable or misread under the new one. Run the precondition below first, on
  either path.
* **Does the artifact fit the account?** The deployments here are exact fit, so a larger
  artifact needs `solana program extend` first, and mainnet refuses an extend under
  **10,240 bytes**; `program deploy`'s automatic extend asks for the exact difference
  and fails the same way. The local validator does not enforce that minimum, so a
  rehearsal cannot catch it.
* **Can the authority fund it?** An upgrade writes the whole artifact into a buffer that
  must be rent-exempt before the final transaction refunds it — about 0.59 SOL at 5,080
  lamports per byte, on top of any extend. A close returns the old account's rent and
  needs only a new keypair, but a closed id can never be used again.

**Precondition — no live v2 deposit under different commitment semantics.** Run against
production and any shared staging database, with the program being changed:

```sql
SELECT b.account_address, b.perpetual, f.status, f.expires_at, b.deposit_tx_hash
FROM bundles b JOIN bundle_fsm f USING (account_address, chain_id)
WHERE b.chain_id = 1151111081099710
  AND b.execution_mode = 'cross_chain_lifi_v1'
  AND b.validator = '<program id>'
  AND (f.status NOT IN ('COMPLETED', 'REFUNDED') OR b.perpetual);
```

It must return no rows, and any returned address must hold zero lamports and no token
account. A live row is refunded through `refund_foreign_bridge` first. Then roll out in
this order: DB check, program, services. Either order between the last two fails closed
at `InvalidPda` before any `invoke_signed`; program first keeps the vectors and the
deployed bytes in the order they were proven.

## Pre-flight

```bash
solana address                       # FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy
solana balance -u mainnet-beta       # a fresh deploy needs the ProgramData rent, about 0.59 SOL
shasum -a 256 target/deploy-bridge/intent_factory.so
solana account SysvarRent111111111111111111111111111111111 -u mainnet-beta --output json
```

Re-read the rent sysvar before each deploy: every cost figure here assumes 5,080
lamports per byte with an exemption threshold of 1.0.

## Deploy a fresh program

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

Use a paid RPC from the start: the public `api.mainnet-beta.solana.com` endpoint could
not land the first deployment's buffer writes. Pass `--max-len` only to buy headroom
for later upgrades; the extra bytes cost rent from the first day. Without
`--upgrade-authority` the fee payer becomes the authority, so the decision under
**Upgrade authority** recurs at every fresh deploy.

### Resume an interrupted deploy

If the deploy stops partway, nothing is deployed and nothing is lost: the buffer keeps
its writes and its rent. The failure output prints a 12-word seed phrase for the
buffer's ephemeral keypair. Recover that keypair and resume onto the same buffer — never
a fresh run:

```bash
# enter the phrase from the failure output; the pubkey it reports must be the buffer
# address from that output, not the program id
solana-keygen recover -o deploy-keys/buffer-<first 6 chars>-keypair.json

solana program deploy target/deploy-bridge/intent_factory.so \
  --program-id deploy-keys/intent_factory-bridge-<n>-keypair.json \
  --buffer deploy-keys/buffer-<first 6 chars>-keypair.json \
  -u <paid-rpc-url> --with-compute-unit-price 50000 --use-rpc --max-sign-attempts 30
```

To abandon it instead, `solana program close --buffers -u <paid-rpc-url>` returns the
buffer's rent. `solana program show --buffers` lists any buffer left open.

## Upgrade in place

```bash
# only when the artifact outgrows the account; mainnet refuses less than 10240
solana program extend <program id> 10240 -u <paid-rpc-url>

solana program deploy target/deploy-bridge/intent_factory.so --program-id <program id> \
  -u <paid-rpc-url> --with-compute-unit-price 50000 --use-rpc --max-sign-attempts 30
```

The upgrade authority signs and, on these deployments, also pays. After an extend the
account is larger than the artifact and the dump is zero-padded, so hash only the
artifact's length of it: `head -c <artifact bytes> /tmp/onchain.so | shasum -a 256`.
Rehearsed on a local validator on 2026-09-21 against dumped mainnet bytes: after a
10,240-byte extend the upgrade found room without extending again, the dump's first
artifact-length bytes hashed to the artifact, the authority was retained and no buffer
was left open.

## Verify

```bash
solana program show 5fXnAjoWPjxoJH7DXvu8ZoBn1tGqrVKqm2CGN6yzLAZh -u mainnet-beta
solana program dump 5fXnAjoWPjxoJH7DXvu8ZoBn1tGqrVKqm2CGN6yzLAZh /tmp/onchain.so -u mainnet-beta
shasum -a 256 /tmp/onchain.so
```

`Data Length` must read 115264 and the dump must hash to `226225c6…` over its full
length (exact fit, no padding). `Authority` must not read `none`: if it does, the
program is final, it can never be upgraded or closed, and its rent is unrecoverable.

## Close and reclaim

Closing returns the ProgramData rent to the recipient and is permanent: the id can never
be redeployed (a deploy to it is refused with "has been closed, use a new Program Id"),
and any intent PDA still holding funds becomes unreachable, because only this program
can sign for it. Before closing, list every bundle minted against it:

```sql
SELECT b.account_address, f.status, b.perpetual, b.deposit_tx_hash
FROM bundles b JOIN bundle_fsm f USING (account_address, chain_id)
WHERE b.validator = '<program id>';
```

Every returned address must hold zero lamports and no token account
(`solana balance <address>`, `spl-token accounts --owner <address>`); refund any that
does through `refund_foreign_bridge` first. `solana transaction-history <program id>`
shows everything the program ever executed. Then:

```bash
# the CLI refuses without --bypass-warning
solana program close <program id> \
  --recipient FWBFarytmqKQajUDiqH6VCAJ2bt4d2Q4X4g38zKQehCy \
  --bypass-warning -u <paid-rpc-url>
```

## Upgrade authority

**Open decision.** The upgrade authority is `FWBFaryt…`, the fleet executor, whose
secret sits in `services/solver/.env`: anyone with that file can upgrade or close this
program. The v1 program moved its authority off that key for exactly this reason.
Either accept the exposure for a program that only ever holds in-flight cross-chain
deposits, or hand the authority to the dedicated key:

```bash
solana program set-upgrade-authority 5fXnAjoWPjxoJH7DXvu8ZoBn1tGqrVKqm2CGN6yzLAZh \
  --new-upgrade-authority 6kSVPt33de1WyPWsUvKrQirYVpHdTQDAQYkShuUboijB \
  -u mainnet-beta
```

The checked form requires the incoming key to sign, which needs it restored from
1Password, but it needs no SOL of its own, since `FWBFaryt…` pays.

## Before the program is usable

The v2 deposit address depends on this program id twice over — it is the PDA's
own program, and the custody slot inside the `isv2` hash preimage. So every
cross-chain deposit address is specific to this deployment, and the services must
be told about it:

* `SOLANA_PROGRAM_ID` stays a single value in both `services/backend` and
  `services/solver`: production deploys the full build, so one id serves same-chain
  and cross-chain. For local cross-chain work point it at this deployment and accept
  that same-chain fails.
* The id is persisted per bundle as `bundles.validator`, so once a bundle is
  minted the program it was derived against travels with it; both refund paths
  read it back from the row.
* The TypeScript side is the monorepo's EXBE-600 work (PR #398): the SDK builders for
  variants 3 and 4, the v2 mint arm, both refund paths and the solver's
  `execute_bridge` emit. The lane opens with EXBE-556 (PR #413), sequenced after the
  full build is live.

## Deployment history

Five deployments, each at a fresh address and each deployed by `FWBFaryt…`, which holds the
live program's upgrade authority; the four closed ones returned their rent to that key.

| Program id | Source | Account | Deployed | Closed | Invocations |
|---|---|---|---|---|---|
| `5fXnAjoWPjxoJH7DXvu8ZoBn1tGqrVKqm2CGN6yzLAZh` | `2ba5bf8` | 115,264 B, exact fit | slot 453842501, 2026-10-06 | live | one `execute_bridge` |
| `8hEU8roFxusYzAJ5Yw1eaRLxG7T444UfhE4JricCop2R` | `23b10b1` | 114,328 B, exact fit | slot 452644295, 2026-10-02 | slot 453842243, 2026-10-06, 0.58166508 SOL | two `execute_bridge` |
| `3UGBWcrSnFuvLLh6RHLBMrfkp9wChZedtyPWqL2XHHSo` | `8fb49b7` | 114,208 B, exact fit | slot 450021130, 2026-09-24 | slot 452640612, 2026-10-02, 0.58105548 SOL | five `execute_bridge`, one `refund_foreign_bridge` |
| `4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea` | `e1c7a20` | 126,808 B: a 116,568 B artifact and 10,240 B of headroom | slot 449085899, 2026-09-21 | slot 450019924, 2026-09-24, 0.64506348 SOL | three `execute_bridge`, one `refund_foreign_bridge` |
| `2djkix1yxsoRQVgDpP4wYRSfCw5iv8brj65jnddwLBoZ` | `185414f` | 115,208 B, exact fit | slot 449053071, 2026-09-21 | slot 449085057, 2026-09-21, 0.58613548 SOL | none |

Signatures, accounts and keypairs:

| Program | Deploy signature | Close signature | ProgramData | Keypair in `deploy-keys/` |
|---|---|---|---|---|
| `5fXnAjoW…` | `uRdNdP7xKLe6GpHu4pG3whP4AVAFansb5CK2mM32dTE8EqLed7VZecVV2PCwzQ9zQBLpwKauYirAL4zSQBAnwBD` | — | `DDdxaqNsP1HJwa4GxYbi5hCm7BGZzj7J5eAZmEMyXe5w` | `intent_factory-bridge-5-keypair.json` |
| `8hEU8roF…` | `5XMJwZ51iqvZmwgHvDVKGNmdJaPdiA453bmqqMaAqBFmDduH98qqgayTKB2r6PjNusoKmnSKKqhm9fjfA2TShvk2` | `5oXXbJXdePYtMepTiP5Qj4ysTXp5QLo1Kc5yfFh4pyrzvusnwG8HeYTYWL1U7oExRRN6RHFGAywL49x3aJooswQ4` | `4AiWYUMaPDqWbUn6n2MNdjSgHsYah9BEbQmnW4iqEQgU` | `intent_factory-bridge-4-keypair.json`; the deploy was resumed onto buffer `587QwcPpREZuT6cG2irvVLxpeFNJXLo8aKMB1jFTtwDn` |
| `3UGBWcrS…` | `3RTvxSeG97tAsvUfhTHxQU11ZR4L7rq26Xc7QoXDhHLvJTmxcehEVW5vSqBn3yCCUTYMYfZu3mCQ88sWHm7zHt9y` | `2VQuGWm37ntpR5JwRgwidfkHNsvGav2kRuGETVa55TFWBsEiKxNYDjNYfMqwn5fcrwyUHHvNNJHFNiAvXvqictVv` | `5zGUi4MxA9PjVb73mSbeEB15d2Lk8H2w58ZdYvxUHqKS` | `intent_factory-bridge-3-keypair.json` |
| `4Qn6aL9Z…` | `2kqxQ4j6PpSGADRxDhr912j47M8CBz7qy1MW4aKNxHogLW5s1veWSTp8Q3g3jjofMtXHXGLXddEvg5mzCM7Rj5ms` | `3oJqTwb1BgK72KwF3YbdPLPfyF8Nj4aYLVzpcbSGL2K1mu6pFGLuLdGzmU418PEupzoj7qqQJwcPncwp1GcTzyEN` | `9T2y96UkxrFUJQhi4XtVyi3PeRQNtFME7Dy4jpY53bJ7` | `intent_factory-bridge-2-keypair.json` |
| `2djkix1y…` | `2MWf4AZHkUjbn2LCNuDZ31YEiDFMCnRHvRp2YzKJkWSBygv7XPUVt3sPyodrMxu2cCV2PYV4BtgU3T73mNExRqMx` | `2oEC4yDU5oayEoacQw1JzqnMGUu6NqaXewAFRHnY34r74XKWrc64rEmFBMSpbfwPwEtDm3izmZSvQzH8FnWQBPM3` | `8yMzngrKVSguTftHipRhuJNMFGPdToQLXaXyb8AXkVM4` | `intent_factory-bridge-keypair.json` |

Builds, with the on-chain sha256 of each deployed artifact (for `4Qn6aL9Z…`, over the first
116,568 bytes of the zero-padded dump):

| Commit | Bridge-only build | Full build | Tests on the full build |
|---|---|---|---|
| `2ba5bf8` | 115,264 B, `226225c68fa939eec3e0f78ac390a8c59c4be6d48143ae7e194c6f339a6385a4` | 141,960 B, `e494a25979aa918886429d452ba174d0fb9dfff947e47bd373e868127c6c88e5` | 254 |
| `23b10b1` | 114,328 B, `f04c7ce3c4be643c7024a7a48f278dc743c8da24390d6650d1b68128647cc1da` | 141,024 B, `388d0953e928b92c5d63f1fa63cbadaa4fe223aba054c71947ddfd836a97944a` | 250 |
| `bb93b4b` | 112,920 B, `57916263b572c7915c3d31d2f7e46024ffaaf814b5afed75ef2fd74c5ae16257` | 139,616 B, `6590ce9e1e9414d6071826d412a8ede4a8e43ba22978b4422b12b8bba5f850ef` | 232 |
| `8fb49b7` | 114,208 B, `2df8cb78d8574fe267c50c98fd56463f26429216701f177b69aa7fc3cb120c21` | 140,544 B, `b3cf77b42e423537e0b902fdd31ab242d4f6019e67dabb19a3c83f047de0f5cb` | 231 |
| `e1c7a20` | 116,568 B, `b6f54b0c2acab84cfca7cbdc37f5a1e4c30a69d48e06501abb6295b62b3deaff` | 142,904 B, `42e0b250a0adb19179c69f60efdb685b579ce039fc518b6f6fd9271a56ae31d0` | 216 |
| `185414f` | 115,208 B, `f96d0238267268cd8b8ec15cf6f1a4aaacc04e31cd3cf804e921d1fadc27b0d7` | — | 27 `execute_bridge` on the bridge-only ELF |

### What each build changed

* **`185414f`** — the v2 family as first written (`05d271c`), behind the default-on v1
  cargo feature. Never invoked; closed when the next build changed the wire.
* **`e1c7a20`** — commits a destination-output floor `min_out` and reads custody from the
  carrier's own account slice: a 43-byte prefix with a `hint_mask`, a 145-byte refund
  payload and a 197-byte preimage, wire-incompatible with the first deployment. Deployed
  with 10,240 bytes of headroom; it ran the first funded drills, including a
  `refund_foreign_bridge` recovery.
* **`8fb49b7`, EXBE-615** — carrier decoding split from the generic policy
  (`CarrierFacts`, `policy::bind`), the deadline checks dropped, and `hint_mask`, hints
  and `amount_in` removed from both wires and the preimage: the current 34-, 137- and
  189-byte layouts, vectors schema `/2`. Wire-incompatible, so the precondition applied.
  The authority held 0.393 SOL against the 0.581 SOL an upgrade buffer needed, so the
  previous program was closed and the build deployed fresh.
* **`bb93b4b`** — `execute_bridge` is SPL-only: a non-token `from_program` is refused
  `WrongTokenProgram` before the CPI section is read. Wire-compatible; never deployed on
  its own.
* **`23b10b1`** — proportional floors: `min_amount` and `min_out` become `min_in_rate` and
  `min_out_rate`, fixed-point over `1e18` and compared cross-multiplied against the vault
  balance read before any CPI. Same layouts but a new meaning for the two words, so the
  precondition applied; vectors schema `/3`.
* **`2ba5bf8`, EXBE-607** — the lifiIntents arm pins the order's trust roots as code
  constants: `input_oracle`, `outputs[0].oracle` and `outputs[0].settler` must be the
  production words (refused `CarrierDataMismatch`), and `outputs[0].context` must be empty
  or the 37-byte `0xe0` exclusive-filler shape (refused `MalformedCarrierData`). Same
  layouts and meanings, so no precondition applied. The artifact is 936 bytes larger than
  the exact-fit account it replaced. A LiFi rotation of a pinned word is a program
  upgrade, in lockstep with the solver's `lifi-intents-oif.ts` constants.
