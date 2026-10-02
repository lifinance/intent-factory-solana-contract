//! Wire vectors for the TypeScript SDK (`@intent-factory/solana-program-sdk`).
//!
//! Every vector below is an `execute_bridge` or `refund_foreign_bridge`
//! instruction this harness encoded from fixed inputs and — in this same test —
//! processed successfully against the program ELF under Mollusk. The JSON is
//! committed at `tests/fixtures/v2-vectors.json` and copied verbatim into the
//! monorepo (`packages/solana-program-sdk/test/fixtures/`), where the SDK spec
//! must reproduce every byte of data and every account meta from the same
//! inputs. The chain of evidence is therefore: SDK bytes == harness bytes, and
//! harness bytes were accepted by the program.
//!
//! A layout change fails this test until the file is regenerated with
//! `UPDATE_VECTORS=1 SBF_OUT_DIR=target/deploy cargo test --test v2_vectors`,
//! and the regenerated file then fails the SDK until it follows.

mod helpers;

use std::fs;
use std::path::PathBuf;
use std::str::FromStr;

use helpers::*;
use intent_factory::bridge::commitment::Terms;
use mollusk_svm::result::{Check, InstructionResult};
use mollusk_svm::Mollusk;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

/// The bridge-only mainnet deployment. Any id would do for the encoding; using
/// the live one makes the PDAs in the file the ones a local drill derives.
const PROGRAM_ID: &str = "4Qn6aL9ZxxaDDgaqr6ci9hVgBdkwcvE8kqnNK6exXjea";

const AMOUNT_IN: u64 = 20_000_000;
const NONCE: u64 = 42;
const FEE: u64 = 50_000;
const RECOVERED: u64 = 1_234_567;
const DECIMALS: u8 = 6;

/// Fixed identities: any 32 bytes are a pubkey, and Mollusk verifies no
/// signatures, so patterned keys keep the file diffable by eye.
fn key(byte: u8) -> Pubkey {
    Pubkey::new_from_array([byte; 32])
}

fn program_id() -> Pubkey {
    Pubkey::from_str(PROGRAM_ID).unwrap()
}

/// The fields both instructions commit to, as the SDK's `BridgeIntentHeader`
/// names them.
struct Header {
    funder: Pubkey,
    mint: Pubkey,
    executor: Pubkey,
    terms: Terms,
    /// `None` is perpetual: the salt hashes no nonce and the wire carries `0`.
    nonce: Option<u64>,
    min_in_rate: u64,
    min_out_rate: u128,
}

impl Header {
    fn flags(&self) -> u8 {
        if self.nonce.is_none() {
            1
        } else {
            0
        }
    }

    fn wire_nonce(&self) -> u64 {
        self.nonce.unwrap_or(0)
    }

    fn pda(&self) -> Pubkey {
        derive_intent_pda_v2(
            &program_id(),
            &self.funder,
            &self.mint,
            &self.executor,
            &self.terms,
            self.nonce,
            self.min_in_rate,
            self.min_out_rate,
        )
    }
}

/// One committed vector: the inputs the SDK is handed, and the bytes it must
/// produce from them.
struct Vector {
    name: &'static str,
    variant: u8,
    token_program: Pubkey,
    header: Header,
    pda: Pubkey,
    /// Variant 3: the CPIs the caller wraps, with their *inner* signer roles
    /// (what the SDK receives), not the downgraded outer metas.
    inner_instructions: Vec<Instruction>,
    /// Variant 4: what is being recovered and who signs.
    foreign_mint: Option<Pubkey>,
    signer: Option<&'static str>,
    instruction: Instruction,
}

// ---------------------------------------------------------------------------
// Scenarios — each processed against the ELF before it is emitted
// ---------------------------------------------------------------------------

fn token_amount(data: &[u8]) -> u64 {
    u64::from_le_bytes(data[64..72].try_into().unwrap())
}

fn account_of<'a>(result: &'a InstructionResult, key: &Pubkey) -> &'a Account {
    result
        .resulting_accounts
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, a)| a)
        .expect("account in result")
}

/// Rebuilds the inner instruction the SDK receives from the outer (downgraded)
/// slice and the override list the block carries: `pos` is 1-based with the
/// callee at 0, and `flags` bit 0 is writable.
fn inner_instruction(slice: &[AccountMeta], overrides: &[(u8, u8)], data: &[u8]) -> Instruction {
    let mut accounts: Vec<AccountMeta> = slice[1..].to_vec();
    for (pos, flags) in overrides {
        let meta = &mut accounts[usize::from(*pos) - 1];
        meta.is_signer = true;
        meta.is_writable = flags & 1 != 0;
    }
    Instruction::new_with_bytes(slice[0].pubkey, data, accounts)
}

/// `execute_bridge` over the captured route: the open alone, or LiFi's fee leg
/// ahead of it (the production shape). Runs the instruction and asserts the
/// escrow received exactly what the order declared.
fn execute_vector(name: &'static str, perpetual: bool, with_fee_leg: bool) -> Vector {
    let token_program = mollusk_svm_programs_token::token::ID;
    let executor = key(0xE1);
    let funder = key(0xF0);
    let mint = key(0xD7);
    let fee_ata = key(0xFE);
    let input_amount = if with_fee_leg {
        AMOUNT_IN - FEE
    } else {
        AMOUNT_IN
    };

    // The rates mint from the reference deposit (the funded amount), the post-fee
    // input and the captured destination minimum, exactly as the SDK does.
    let (min_in_rate, min_out_rate) =
        commitment_rates(AMOUNT_IN, input_amount, CAPTURED_OUTPUT_AMOUNT);
    let header = Header {
        funder,
        mint,
        executor,
        terms: OpenParams::captured(Pubkey::default(), mint, input_amount).terms(),
        nonce: if perpetual { None } else { Some(NONCE) },
        min_in_rate,
        min_out_rate,
    };
    let pda = header.pda();
    let pda_ata = derive_associated_token_address(&pda, &mint, &token_program);

    let open_data = lifi_open_data(&OpenParams::captured(pda, mint, input_amount));
    let order_id = lifi_order_id(&open_data);
    let custody = lifi_custody_ata(&order_id, &mint, &token_program);

    let mut cpi_blocks = Vec::new();
    let mut cpi_accounts: Vec<AccountMeta> = Vec::new();
    let mut inner_instructions = Vec::new();

    if with_fee_leg {
        // `TransferChecked`: amount, decimals; the PDA authorizes at slice index 4.
        let mut fee_data = vec![12u8];
        fee_data.extend_from_slice(&FEE.to_le_bytes());
        fee_data.push(DECIMALS);
        let overrides = [(4u8, 0b10u8)];
        let slice = vec![
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new(pda_ata, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new(fee_ata, false),
            AccountMeta::new_readonly(pda, false),
        ];
        cpi_blocks.push(cpi_block(5, &overrides, &fee_data));
        inner_instructions.push(inner_instruction(&slice, &overrides, &fee_data));
        cpi_accounts.extend(slice);
    }

    let open_overrides = [(1u8, 0b11u8), (2u8, 0b10u8)];
    let mut open_slice = vec![AccountMeta::new_readonly(LIFI_INTENTS_ID, false)];
    open_slice.extend(lifi_open_cpi_accounts(
        &executor,
        &pda,
        &mint,
        &token_program,
        &order_id,
    ));
    cpi_blocks.push(cpi_block(12, &open_overrides, &open_data));
    inner_instructions.push(inner_instruction(&open_slice, &open_overrides, &open_data));
    cpi_accounts.extend(open_slice);

    let data = execute_bridge_data(
        header.flags(),
        header.wire_nonce(),
        header.min_in_rate,
        header.min_out_rate,
        &cpi_blocks,
    );
    let instruction = build_execute_bridge_instruction(
        program_id(),
        executor,
        pda,
        funder,
        token_program,
        pda_ata,
        cpi_accounts,
        data,
    );

    let mut mollusk = Mollusk::new(&program_id(), "intent_factory");
    mollusk_svm_programs_token::token::add_program(&mut mollusk);
    mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
    add_settler_program(&mut mollusk);
    mollusk.sysvars.clock.unix_timestamp = i64::from(CAPTURED_FILL_DEADLINE) - 3600;

    let mut accounts = vec![
        (
            executor,
            Account::new(1_000_000_000, 0, &solana_sdk_ids::system_program::ID),
        ),
        (pda, Account::default()),
        (funder, empty_account()),
        mollusk_svm_programs_token::token::keyed_account(),
        (
            pda_ata,
            token_account(&pda, &mint, AMOUNT_IN, &token_program),
        ),
        (custody, Account::default()),
        settler_keyed_account(),
        (settler_escrow_pda(), settler_escrow_account()),
        (order_context_pda(&order_id), Account::default()),
        (consumed_order_pda(&order_id), Account::default()),
        (mint, mint_account(DECIMALS, &token_program)),
        mollusk_svm_programs_token::associated_token::keyed_account(),
        (
            solana_sdk_ids::system_program::ID,
            executable_system_program_account(),
        ),
    ];
    if with_fee_leg {
        accounts.push((fee_ata, token_account(&key(0xAB), &mint, 0, &token_program)));
    }

    let result =
        mollusk.process_and_validate_instruction(&instruction, &accounts, &[Check::success()]);
    assert_eq!(
        token_amount(&account_of(&result, &custody).data),
        input_amount,
        "{name}: the escrow did not receive the declared input"
    );
    if with_fee_leg {
        assert_eq!(token_amount(&account_of(&result, &fee_ata).data), FEE);
    }

    Vector {
        name,
        variant: 3,
        token_program,
        header,
        pda,
        inner_instructions,
        foreign_mint: None,
        signer: None,
        instruction,
    }
}

/// `refund_foreign_bridge`: SPL or SOL, signed by the funder or the executor,
/// recovering the bound mint or a foreign one. Runs the instruction and asserts
/// the funder received the recovery.
fn refund_vector(
    name: &'static str,
    perpetual: bool,
    sol: bool,
    executor_signs: bool,
    foreign: bool,
) -> Vector {
    let token_program = mollusk_svm_programs_token::token::ID;
    let executor = key(0xE1);
    let funder = key(0xF0);
    let bound_mint = if sol {
        solana_sdk_ids::system_program::ID
    } else {
        key(0xD7)
    };
    let recovered_mint = if foreign { key(0xC5) } else { bound_mint };
    let (min_in_rate, min_out_rate) =
        commitment_rates(AMOUNT_IN, AMOUNT_IN - FEE, CAPTURED_OUTPUT_AMOUNT);

    let header = Header {
        funder,
        mint: bound_mint,
        executor,
        terms: refund_bridge_terms(),
        nonce: if perpetual { None } else { Some(NONCE) },
        min_in_rate,
        min_out_rate,
    };
    let pda = header.pda();
    let data = refund_foreign_bridge_payload(
        header.flags(),
        header.wire_nonce(),
        header.min_in_rate,
        header.min_out_rate,
        &bound_mint,
        &header.terms,
    );
    let funder_signs = !executor_signs;

    let mut mollusk = Mollusk::new(&program_id(), "intent_factory");

    let (instruction, accounts, landing) = if sol {
        let instruction = build_refund_foreign_bridge_sol_instruction(
            program_id(),
            executor,
            pda,
            funder,
            executor_signs,
            funder_signs,
            data,
        );
        let accounts = vec![
            (executor, empty_account()),
            (
                pda,
                Account::new(1_500_000, 0, &solana_sdk_ids::system_program::ID),
            ),
            (funder, empty_account()),
            (
                solana_sdk_ids::system_program::ID,
                executable_system_program_account(),
            ),
        ];
        (instruction, accounts, funder)
    } else {
        mollusk_svm_programs_token::token::add_program(&mut mollusk);
        mollusk_svm_programs_token::associated_token::add_program(&mut mollusk);
        add_memo_program(&mut mollusk);

        let pda_ata = derive_associated_token_address(&pda, &recovered_mint, &token_program);
        let funder_ata = derive_associated_token_address(&funder, &recovered_mint, &token_program);
        // The signer pays and must be writable; a non-signing executor is
        // address-only, exactly as the SDK builds it.
        let instruction = build_refund_foreign_bridge_spl_instruction(
            program_id(),
            executor,
            pda,
            funder,
            token_program,
            pda_ata,
            funder_ata,
            recovered_mint,
            executor_signs,
            funder_signs,
            executor_signs,
            data,
        );
        let accounts = vec![
            (
                executor,
                Account::new(10_000_000, 0, &solana_sdk_ids::system_program::ID),
            ),
            (pda, Account::default()),
            (
                funder,
                Account::new(10_000_000, 0, &solana_sdk_ids::system_program::ID),
            ),
            mollusk_svm_programs_token::token::keyed_account(),
            (
                pda_ata,
                token_account(&pda, &recovered_mint, RECOVERED, &token_program),
            ),
            (funder_ata, Account::default()),
            (recovered_mint, mint_account(DECIMALS, &token_program)),
            (
                solana_sdk_ids::system_program::ID,
                executable_system_program_account(),
            ),
            mollusk_svm_programs_token::associated_token::keyed_account(),
            memo_keyed_account(),
        ];
        (instruction, accounts, funder_ata)
    };

    let result =
        mollusk.process_and_validate_instruction(&instruction, &accounts, &[Check::success()]);
    if sol {
        assert_eq!(
            account_of(&result, &pda).lamports,
            0,
            "{name}: vault not swept"
        );
        assert!(
            account_of(&result, &landing).lamports > 0,
            "{name}: funder got nothing"
        );
    } else {
        assert_eq!(
            token_amount(&account_of(&result, &landing).data),
            RECOVERED,
            "{name}: the funder's ATA did not receive the recovery"
        );
    }

    Vector {
        name,
        variant: 4,
        token_program,
        header,
        pda,
        inner_instructions: Vec::new(),
        foreign_mint: Some(recovered_mint),
        signer: Some(if executor_signs { "executor" } else { "funder" }),
        instruction,
    }
}

fn all_vectors() -> Vec<Vector> {
    vec![
        execute_vector("execute_bridge/spl-open-only", false, false),
        execute_vector("execute_bridge/spl-fee-leg-then-open", false, true),
        execute_vector("execute_bridge/spl-perpetual-open-only", true, false),
        refund_vector(
            "refund_foreign_bridge/spl-funder-signs",
            false,
            false,
            false,
            false,
        ),
        refund_vector(
            "refund_foreign_bridge/spl-executor-signs",
            false,
            false,
            true,
            false,
        ),
        refund_vector(
            "refund_foreign_bridge/spl-foreign-mint-executor-signs",
            false,
            false,
            true,
            true,
        ),
        refund_vector(
            "refund_foreign_bridge/spl-perpetual-funder-signs",
            true,
            false,
            false,
            false,
        ),
        refund_vector(
            "refund_foreign_bridge/sol-executor-signs",
            false,
            true,
            true,
            false,
        ),
        refund_vector(
            "refund_foreign_bridge/sol-funder-signs",
            false,
            true,
            false,
            false,
        ),
    ]
}

// ---------------------------------------------------------------------------
// A deterministic JSON writer — no serde, so the file is byte-stable and this
// crate gains no dependency for a test fixture.
// ---------------------------------------------------------------------------

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn role(meta: &AccountMeta) -> &'static str {
    match (meta.is_signer, meta.is_writable) {
        (true, true) => "WRITABLE_SIGNER",
        (true, false) => "READONLY_SIGNER",
        (false, true) => "WRITABLE",
        (false, false) => "READONLY",
    }
}

fn json_accounts(metas: &[AccountMeta], indent: &str) -> String {
    let inner = format!("{indent}  ");
    let rows: Vec<String> = metas
        .iter()
        .map(|m| {
            format!(
                "{inner}{{ \"address\": \"{}\", \"role\": \"{}\" }}",
                m.pubkey,
                role(m)
            )
        })
        .collect();
    format!("[\n{}\n{indent}]", rows.join(",\n"))
}

fn json_instruction(ix: &Instruction, indent: &str) -> String {
    let inner = format!("{indent}  ");
    format!(
        "{{\n{inner}\"programAddress\": \"{}\",\n{inner}\"accounts\": {},\n{inner}\"dataHex\": \"{}\"\n{indent}}}",
        ix.program_id,
        json_accounts(&ix.accounts, &inner),
        hex(&ix.data)
    )
}

fn json_vector(v: &Vector) -> String {
    let h = &v.header;
    let nonce = match h.nonce {
        Some(n) => format!("\"{n}\""),
        None => "null".to_string(),
    };
    let mut fields = vec![
        format!("      \"name\": \"{}\"", v.name),
        format!("      \"variant\": {}", v.variant),
        format!("      \"tokenProgram\": \"{}\"", v.token_program),
        format!(
            "      \"header\": {{\n        \"funder\": \"{}\",\n        \"mint\": \"{}\",\n        \"executor\": \"{}\",\n        \"terms\": {{ \"destChainId\": \"{}\", \"recipient\": \"{}\", \"destToken\": \"{}\" }},\n        \"nonce\": {nonce},\n        \"minInRate\": \"{}\",\n        \"minOutRate\": \"{}\"\n      }}",
            h.funder,
            h.mint,
            h.executor,
            h.terms.dest_chain_id,
            hex(&h.terms.recipient),
            hex(&h.terms.dest_token),
            h.min_in_rate,
            h.min_out_rate
        ),
        format!("      \"pda\": \"{}\"", v.pda),
    ];
    if v.variant == 3 {
        let inner: Vec<String> = v
            .inner_instructions
            .iter()
            .map(|ix| format!("        {}", json_instruction(ix, "        ")))
            .collect();
        fields.push(format!(
            "      \"innerInstructions\": [\n{}\n      ]",
            inner.join(",\n")
        ));
    } else {
        fields.push(format!(
            "      \"foreignMint\": \"{}\"",
            v.foreign_mint
                .expect("refund vectors name the recovered mint")
        ));
        fields.push(format!(
            "      \"signer\": \"{}\"",
            v.signer.expect("refund vectors name the signer")
        ));
    }
    fields.push(format!(
        "      \"accounts\": {}",
        json_accounts(&v.instruction.accounts, "      ")
    ));
    fields.push(format!(
        "      \"dataHex\": \"{}\"",
        hex(&v.instruction.data)
    ));
    format!("    {{\n{}\n    }}", fields.join(",\n"))
}

fn render(vectors: &[Vector]) -> String {
    let body: Vec<String> = vectors.iter().map(json_vector).collect();
    format!(
        "{{\n  \"schema\": \"intent-factory-solana/v2-wire-vectors/3\",\n  \"source\": \"tests/v2_vectors.rs — every vector was processed successfully against the program ELF under Mollusk before being written; regenerate with UPDATE_VECTORS=1 SBF_OUT_DIR=target/deploy cargo test --test v2_vectors\",\n  \"programId\": \"{PROGRAM_ID}\",\n  \"vectors\": [\n{}\n  ]\n}}\n",
        body.join(",\n")
    )
}

fn vectors_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v2-vectors.json")
}

/// The committed vectors are exactly what this harness encodes today, and every
/// one of them executes. `UPDATE_VECTORS=1` rewrites the file instead of
/// comparing, for a deliberate layout change.
#[test]
fn the_committed_v2_wire_vectors_are_current() {
    let rendered = render(&all_vectors());
    let path = vectors_path();
    if std::env::var_os("UPDATE_VECTORS").is_some() {
        fs::write(&path, &rendered).expect("write tests/fixtures/v2-vectors.json");
    }
    let committed = fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "{} is missing; generate it with UPDATE_VECTORS=1 SBF_OUT_DIR=target/deploy cargo test --test v2_vectors",
            path.display()
        )
    });
    assert!(
        rendered == committed,
        "the committed v2 wire vectors are stale. Regenerate with UPDATE_VECTORS=1 SBF_OUT_DIR=target/deploy cargo test --test v2_vectors, then copy tests/fixtures/v2-vectors.json to the monorepo's packages/solana-program-sdk/test/fixtures/"
    );
}

/// The shape the SDK relies on: the variant-3 prefix is 35 bytes with the
/// variant byte (`cpi_count` at offset 34), and variant 4 is exactly 138.
#[test]
fn the_vectors_have_the_documented_fixed_sizes() {
    for v in all_vectors() {
        let d = &v.instruction.data;
        match v.variant {
            3 => {
                assert_eq!(d[0], 3);
                assert_eq!(
                    usize::from(d[34]),
                    v.inner_instructions.len(),
                    "{}: cpi_count",
                    v.name
                );
            }
            4 => assert_eq!(d.len(), 138, "{}", v.name),
            _ => unreachable!(),
        }
    }
}
