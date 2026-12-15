#![allow(non_camel_case_types)]

// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Result};
use colored::*;
use serde::Serialize;
use strum::Display;
use tracing::{info, warn};

use b3::messages::artifact::Configuration;
use b3::messages::message::Message;
use b3::messages::message::VerifiedMessage;
use b3::messages::newtypes::*;
use b3::messages::statement::StatementType;

use crate::protocol::board::grpc_m::GrpcB3;
use crate::protocol::predicate::Predicate;
use crate::protocol::trustee2::Trustee;

use crate::util::dbg_hash;
use crate::verify::datalog::Target;
use crate::verify::datalog::Verified;

use std::collections::BTreeSet;
use strand::context::Ctx;
use strand::serialization::StrandDeserialize;

/*
Verifies the election data published on the bulletin board to implement universal verifiability. The key elements
that need to be verified are:

1) Public key verification
    1.1 The public key was correctly constructed (given the public data).
    1.2 The individual trustee verification keys were correctly constructed (given the public data).
2) Ballots
    2.1 The ballots are associated to the public key by the protocol manager.
3) Mixing
    3.1 The ballots are the source of ciphertexts in the first link in the mixing chain.
    3.2 The proof of shuffle for each link in the mixing chain verifies.
    3.3 The number of links in the mixing chain is equal to the specified threshold.
    3.4 There are no duplicate trustees in the mixing chain.
4) Decryption
    4.1 The ciphertexts used as the input to decryption correspond to the output of the last link in the mixing chain.
    4.2 The proof of decryption linking the decryption ciphertexts to the plaintexts verifies with respect to the trustee verification keys.
    4.3 The combination of decryption factors matches the published plaintexts.

The verifier performs checks that map to these steps, as well as additional consistency checks. See below.
*/

///////////////////////////////////////////////////////////////////////////
// Check symbolic constants
///////////////////////////////////////////////////////////////////////////

#[derive(PartialEq, Eq, Hash, Display, Serialize)]
enum Check {
    /*
    The configuration is valid as per Configuration::is_valid:
    1) The number of trustees ranges from 2 to 12 (crate::protocol::MAX_TRUSTEES).
    2) The threshold ranges from 2 to the number of trustees.
    3) There are no duplicate trustees.
    */
    CONFIGURATION_VALID,
    /*
    All message signatures verify, with respect to their specified sender public key.
    */
    MESSAGE_SIGNATURES_VALID,
    /*
    All messages refer to the same configuration file that is checked
    with CONFIGURATION_VALID.
    */
    MESSAGES_CFG_VALID,
    /*
    The public key information has been correctly constructed (given public data):
    1) The public key has been correctly constructed.
    2) The trustee verification keys have been correctly constructed.
    3) All trustees have signed the public key statement, which asserts correctness
    of private shares (VSS).
    4) Each trustee's shares have the expected number of commitments and encrypted
    shares and, under DkgCommitmentProofPolicy::SchnorrPok, carry a valid proof of
    knowledge of the discrete log of the trustee's first commitment.
    */
    PK_VALID,
    /*
    The protocol manager's signature on the ballots and public key verifies.
    */
    BALLOTS_PK_VALID,
    /*
    The first link in the mixing chain takes the ballots as input.
    */
    MIX_START_VALID,
    /*
    The last link in the mixing chain outputs the ciphertexts inputted to decryption.
    */
    MIX_END_VALID,
    /*
    1) The number of links in the mixing chain is equal to the threshold specified
    in the configuration.
    2) The proof of shuffle for each link in the chain verifies.
    */
    MIX_VALID,
    /*
    Each of the links in the mixing chain was produced by a different trustee.
    */
    MIX_UNIQUE_VALID,
    /*
    The proof of decryption linking the decryption ciphertexts to the decryption factors verifies
    with respect to the public key information.
    */
    DECRYPTION_VALID,
    /*
    The combination of decryption factors matches the published plaintexts.
    */
    PLAINTEXTS_VALID,
    /*
    The set of batches is complete:
    1) There is at least one batch of ballots.
    2) Every batch of ballots has published plaintexts, and is therefore a verification target.
    3) If a list of expected batches is given, the verification targets match it exactly.
    */
    BATCHES_COMPLETE,
}

pub struct Verifier<C: Ctx> {
    trustee: Trustee<C>,
    board: GrpcB3,
    board_name: String,
    expected_batches: Option<Vec<BatchNumber>>,
    expected_cfg_h: Option<ConfigurationHash>,
}
impl<C: Ctx> Verifier<C> {
    pub fn new(trustee: Trustee<C>, board: GrpcB3, board_name: &str) -> Verifier<C> {
        Verifier {
            trustee,
            board,
            board_name: board_name.to_string(),
            expected_batches: None,
            expected_cfg_h: None,
        }
    }

    /// Requires the verified batches to be exactly the given ones.
    pub fn with_expected_batches(mut self, batches: Vec<BatchNumber>) -> Verifier<C> {
        self.expected_batches = Some(batches);
        self
    }

    /// Requires the board's configuration to have the given hash.
    pub fn with_expected_cfg_hash(mut self, cfg_h: ConfigurationHash) -> Verifier<C> {
        self.expected_cfg_h = Some(cfg_h);
        self
    }

    pub async fn run(&mut self) -> Result<()> {
        info!(
            "{}",
            format!("Verifying board '{}'", self.board_name).bold()
        );

        let messages = self.board.get_all_messages(&self.board_name, -1).await?;
        let messages: Vec<(Message, i64)> = messages
            .iter()
            .map(|m| {
                Message::strand_deserialize(&m.message)
                    .map(|message| (message, m.id))
                    .map_err(|e| anyhow!("Could not deserialize board message {}: {}", m.id, e))
            })
            .collect::<Result<_>>()?;

        verify_messages(
            &mut self.trustee,
            &self.board_name,
            messages,
            self.expected_batches.as_deref(),
            self.expected_cfg_h.as_ref(),
        )
    }
}

fn verify_messages<C: Ctx>(
    trustee: &mut Trustee<C>,
    board_name: &str,
    messages: Vec<(Message, i64)>,
    expected_batches: Option<&[BatchNumber]>,
    expected_cfg_h: Option<&ConfigurationHash>,
) -> Result<()> {
    let mut vr = VerificationResult::new(board_name);
    vr.add_target(Check::CONFIGURATION_VALID);
    vr.add_target(Check::MESSAGE_SIGNATURES_VALID);
    vr.add_target(Check::MESSAGES_CFG_VALID);
    vr.add_target(Check::PK_VALID);
    vr.add_target(Check::BATCHES_COMPLETE);

    let cfg_message: Vec<&Message> = messages
        .iter()
        .filter(|m| m.0.statement.get_kind() == StatementType::Configuration)
        .map(|m| &m.0)
        .collect();

    let cfg_message = match cfg_message.as_slice() {
        [m] => *m,
        _ => {
            return Err(anyhow!(
                "Board must have exactly one Configuration message, found {}",
                cfg_message.len()
            ))
        }
    };
    let cfg_bytes = cfg_message
        .artifact
        .as_ref()
        .ok_or_else(|| anyhow!("Configuration message has no artifact"))?;
    let cfg_h = strand::hash::hash_to_array(&cfg_bytes)?;
    let cfg = Configuration::<C>::strand_deserialize(&cfg_bytes)?;
    let cfg_hex = hex::encode(cfg_h);
    match expected_cfg_h {
        Some(expected) if expected.0 != cfg_h => {
            return Err(anyhow!(
                "Board configuration hash {} does not match the expected hash {}",
                cfg_hex,
                hex::encode(expected.0)
            ));
        }
        Some(_) => info!("Configuration matches the expected hash [{}]", cfg_hex),
        None => warn!(
            "No expected configuration hash given, compare the board configuration hash [{}] with its published value",
            cfg_hex
        ),
    }
    info!("Verifying configuration [{}]", dbg_hash(&cfg_h));

    vr.add_result(
        Check::CONFIGURATION_VALID,
        cfg.is_valid(),
        &dbg_hash(&cfg_h),
    );

    // Ensure that all messages refer to the correct configuration

    let correct_cfg = messages
        .iter()
        .filter(|m| m.0.statement.get_cfg_h() == cfg_h)
        .count();
    vr.add_result(
        Check::MESSAGES_CFG_VALID,
        correct_cfg == messages.len(),
        &dbg_hash(&cfg_h),
    );

    // Verify message signatures

    info!("Verifying signatures for {} messages..", messages.len());

    let vmessages: Result<Vec<VerifiedMessage>> =
        messages.iter().map(|m| m.0.verify(&cfg)).collect();
    let vmessages = vmessages?;
    vr.add_result(Check::MESSAGE_SIGNATURES_VALID, true, &vmessages.len());

    // Derive per-batch verification targets

    let mut predicates = vec![];
    let mut board_batches = BTreeSet::new();
    // Skip the configuration message
    for message in vmessages
        .iter()
        .filter(|m| m.statement.get_kind() != StatementType::Configuration)
    {
        let predicate =
            Predicate::from_statement::<C>(&message.statement, message.signer_position, &cfg)?;
        if let Some(batch) = statement_batch(&predicate) {
            board_batches.insert(batch);
        }
        predicates.push(predicate);
    }
    predicates.push(Predicate::get_verifier_bootstrap_predicate(&cfg).unwrap());

    info!("{}", "Deriving verification targets..".blue());
    let (_, targets, _) = crate::verify::datalog::S.run(&predicates);
    for t in &targets {
        let tvr = t.get_verification_result();
        info!("Add verification target [batch {}]", t.get_batch());
        vr.add_child(tvr);
    }
    let target_batches: BTreeSet<BatchNumber> = targets.iter().map(|t| t.get_batch()).collect();
    check_batches(&mut vr, &board_batches, &target_batches, expected_batches);

    // Run verifying actions

    info!("{}", "Running verifying actions..".blue());
    // Trustee running in verifier mode
    let output_messages = trustee.verify(messages)?;
    info!("{}", "Verifying actions complete".blue());
    for message in output_messages {
        let predicate = Predicate::from_statement::<C>(&message.statement, VERIFIER_INDEX, &cfg)?;
        info!("Verifying action yields predicate [{}]", predicate);
        predicates.push(predicate);
    }

    // Collect verification results

    info!("{}", "Collecting verification results".blue());
    let (root, _targets, verified) = crate::verify::datalog::S.run(&predicates);

    let mut pk_h = None;
    let root = root.iter().next();
    if let Some(root) = root {
        pk_h = Some(root.1);
        vr.add_result(Check::PK_VALID, true, &dbg_hash(&root.1 .0));
    }

    for v in verified {
        v.add_results(
            &mut vr,
            targets.iter().find(|t| t.1 == v.1).unwrap(),
            &cfg,
            &pk_h,
        )?;
    }

    // Summary

    info!("{}", vr);

    vr.ensure_complete()
}

/// The batch a board statement belongs to, if any.
fn statement_batch(predicate: &Predicate) -> Option<BatchNumber> {
    match predicate {
        Predicate::Ballots(_, batch, ..)
        | Predicate::Mix(_, batch, ..)
        | Predicate::MixSigned(_, batch, ..)
        | Predicate::DecryptionFactors(_, batch, ..)
        | Predicate::Plaintexts(_, batch, ..)
        | Predicate::PlaintextsSigned(_, batch, ..) => Some(*batch),
        _ => None,
    }
}

/// Requires a verification target for every batch that a board statement
/// names (ballots, mixes, decryption factors, plaintexts) and, if given,
/// for exactly the expected batches. Missing batches are added as children
/// with unpopulated checks so that the report names them.
fn check_batches(
    vr: &mut VerificationResult,
    board_batches: &BTreeSet<BatchNumber>,
    target_batches: &BTreeSet<BatchNumber>,
    expected_batches: Option<&[BatchNumber]>,
) {
    let mut required: BTreeSet<BatchNumber> = board_batches.clone();
    let mut unexpected = BTreeSet::new();
    if let Some(expected) = expected_batches {
        let expected: BTreeSet<BatchNumber> = expected.iter().cloned().collect();
        unexpected = target_batches.difference(&expected).cloned().collect();
        required.extend(expected);
    }
    let missing: BTreeSet<BatchNumber> = required.difference(target_batches).cloned().collect();

    for batch in &missing {
        vr.add_child(batch_verification_result(*batch));
    }

    let complete = !target_batches.is_empty() && missing.is_empty() && unexpected.is_empty();
    let metadata = if complete {
        format!("{} batches", target_batches.len())
    } else {
        format!(
            "verified {:?}, missing {:?}, unexpected {:?}",
            target_batches, missing, unexpected
        )
    };
    vr.add_result(Check::BATCHES_COMPLETE, complete, &metadata);
}

fn batch_verification_result(batch: BatchNumber) -> VerificationResult {
    let mut vr = VerificationResult::new(&batch.to_string());
    vr.add_target(Check::BALLOTS_PK_VALID);
    vr.add_target(Check::MIX_START_VALID);
    vr.add_target(Check::MIX_END_VALID);
    vr.add_target(Check::MIX_VALID);
    vr.add_target(Check::MIX_UNIQUE_VALID);
    vr.add_target(Check::DECRYPTION_VALID);
    vr.add_target(Check::PLAINTEXTS_VALID);

    vr
}

impl Target {
    fn get_verification_result(&self) -> VerificationResult {
        batch_verification_result(self.get_batch())
    }
    fn _get_cfg_h(&self) -> ConfigurationHash {
        self.0
    }
    fn get_batch(&self) -> BatchNumber {
        self.1
    }
    fn get_pk_h(&self) -> PublicKeyHash {
        self.2
    }
    fn get_ballots_h(&self) -> CiphertextsHash {
        self.3
    }
    fn get_plaintexts_h(&self) -> PlaintextsHash {
        self.4
    }
}

impl Verified {
    fn add_results<C: Ctx>(
        &self,
        vr: &mut VerificationResult,
        target: &Target,
        cfg: &Configuration<C>,
        pk_h: &Option<PublicKeyHash>,
    ) -> Result<()> {
        let mixing_hs = self.get_mixing_hs();
        let filtered_mixes: Vec<[u8; 64]> = mixing_hs
            .0
            .into_iter()
            .filter(|h| *h != [0u8; 64])
            .collect();

        let b = &self.get_batch().to_string();
        let child = vr
            .children
            .get_mut(b)
            .expect(&format!("no target for batch '{}'", b));

        assert_eq!(self.get_batch(), target.get_batch());

        child.add_result(
            Check::BALLOTS_PK_VALID,
            *pk_h == Some(target.get_pk_h()),
            &dbg_hash(&target.get_pk_h().0),
        );
        child.add_result(
            Check::MIX_START_VALID,
            filtered_mixes[0] == target.get_ballots_h().0
                && filtered_mixes[0] == self.get_ballots_h().0,
            &dbg_hash(&target.get_ballots_h().0),
        );
        child.add_result(
            Check::MIX_END_VALID,
            filtered_mixes[cfg.threshold] == self.get_decryption_input_h().0,
            &cfg.threshold,
        );
        // subtract one since the number of hashes includes the source and the target, eg ballots => mix1 => mix2 has length 3, but threshold = 2
        child.add_result(
            Check::MIX_VALID,
            filtered_mixes.len() - 1 == cfg.threshold,
            &cfg.threshold,
        );
        // This is already certified by the datalog predicates
        child.add_result(Check::MIX_UNIQUE_VALID, true, &filtered_mixes.len());
        child.add_result(
            Check::DECRYPTION_VALID,
            self.get_decryption_pk_h() == target.get_pk_h(),
            &dbg_hash(&target.get_pk_h().0),
        );
        child.add_result(
            Check::PLAINTEXTS_VALID,
            self.get_plaintexts_h() == target.get_plaintexts_h(),
            &dbg_hash(&self.get_plaintexts_h().0),
        );

        Ok(())
    }

    fn _get_cfg_h(&self) -> ConfigurationHash {
        self.0
    }
    fn get_batch(&self) -> BatchNumber {
        self.1
    }
    fn get_ballots_h(&self) -> CiphertextsHash {
        self.2
    }
    fn get_decryption_input_h(&self) -> CiphertextsHash {
        self.3
    }
    fn get_decryption_pk_h(&self) -> PublicKeyHash {
        self.4
    }
    fn get_plaintexts_h(&self) -> PlaintextsHash {
        self.5
    }
    fn get_mixing_hs(&self) -> MixingHashes {
        self.6
    }
}

use std::collections::HashMap;
#[derive(Serialize)]
struct VerificationResult {
    name: String,
    targets: HashMap<Check, VerificationItem>,
    children: HashMap<String, VerificationResult>,
}
impl VerificationResult {
    fn new(name: &str) -> VerificationResult {
        VerificationResult {
            name: name.to_string(),
            targets: HashMap::new(),
            children: HashMap::new(),
        }
    }
    fn add_target(&mut self, name: Check) {
        self.targets.insert(name, VerificationItem::new());
    }
    fn add_result<D: std::fmt::Display>(&mut self, name: Check, result: bool, metadata: &D) {
        let value = self
            .targets
            .get_mut(&name)
            .expect(&format!("no target for '{}'", &name));
        value.result = result;
        value.metadata = metadata.to_string();
    }
    fn add_child(&mut self, child: VerificationResult) {
        self.children.insert(child.name.clone(), child);
    }

    fn ensure_complete(&self) -> Result<()> {
        let (_, not_ok, _) = self.totals();
        anyhow::ensure!(
            not_ok == 0,
            "Verification failed: {} required checks failed or were incomplete",
            not_ok
        );
        Ok(())
    }

    fn totals(&self) -> (u64, u64, usize) {
        let mut ok = 0;
        let mut not_ok = 0;
        for (_name, value) in &self.targets {
            if value.result {
                ok = ok + 1;
            } else {
                not_ok = not_ok + 1;
            }
        }
        for (_name, child) in &self.children {
            let (ok_, not_ok_, _) = child.totals();
            ok += ok_;
            not_ok += not_ok_;
        }

        (ok, not_ok, self.children.len())
    }
}

#[derive(Serialize)]
struct VerificationItem {
    pub result: bool,
    pub metadata: String,
}
impl VerificationItem {
    fn new() -> VerificationItem {
        VerificationItem {
            result: false,
            metadata: String::from(""),
        }
    }
}

impl std::fmt::Display for VerificationResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let json = serde_json::to_string_pretty(&self);
        writeln!(f, "VerificationResult:")?;
        let json = json.unwrap();
        let json_color = json.replace("true", &"true".green().to_string());
        let json_color = json_color.replace("false", &"false".red().to_string());
        writeln!(f, "{}", json_color)?;
        let (ok, not_ok, batches) = self.totals();
        let checks = format!("{} / {}", ok, (ok + not_ok));
        if not_ok == 0 {
            writeln!(f, "[{}] checks pass ({} batches)", checks.green(), batches)?;
        } else {
            writeln!(f, "[{}] checks pass ({} batches)", checks.red(), batches)?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{check_batches, verify_messages, Check, VerificationResult};
    use b3::messages::artifact::{Ballots, Configuration};
    use b3::messages::message::Message;
    use b3::messages::newtypes::{
        BatchNumber, PublicKeyHash, MAX_TRUSTEES, NULL_TRUSTEE, VERIFIER_INDEX,
    };
    use b3::messages::statement::StatementType;
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};
    use strand::backend::ristretto::RistrettoCtx;
    use strand::context::Ctx;
    use strand::elgamal::{Ciphertext, PublicKey};
    use strand::serialization::{StrandDeserialize, StrandSerialize};
    use strand::signature::StrandSignatureSk;

    use crate::protocol::predicate::Predicate;
    use crate::protocol::trustee2::Trustee;
    use crate::test::protocol_test_memory::create_protocol_test;
    use crate::test::vector_session::VectorSession;

    fn result_with_check(name: &str, check: Check, result: Option<bool>) -> VerificationResult {
        let mut verification = VerificationResult::new(name);
        verification.add_target(check);
        if let Some(result) = result {
            let item = verification.targets.values_mut().next().unwrap();
            item.result = result;
        }
        verification
    }

    #[test]
    fn complete_root_and_children_succeed() {
        let mut root = result_with_check("board", Check::CONFIGURATION_VALID, Some(true));
        let mut child = result_with_check("batch", Check::MIX_VALID, Some(true));
        child.add_child(result_with_check(
            "nested",
            Check::PLAINTEXTS_VALID,
            Some(true),
        ));
        root.add_child(child);

        assert!(root.ensure_complete().is_ok());
        assert_eq!(root.totals(), (3, 0, 1));
    }

    #[test]
    fn failed_root_check_is_rejected() {
        let root = result_with_check("board", Check::CONFIGURATION_VALID, Some(false));

        assert!(root.ensure_complete().is_err());
    }

    #[test]
    fn missing_root_check_is_rejected() {
        let root = result_with_check("board", Check::PK_VALID, None);

        assert!(root.ensure_complete().is_err());
    }

    #[test]
    fn failed_child_check_is_rejected() {
        let mut root = result_with_check("board", Check::PK_VALID, Some(true));
        root.add_child(result_with_check("batch", Check::MIX_VALID, Some(false)));

        assert!(root.ensure_complete().is_err());
    }

    #[test]
    fn missing_child_check_is_rejected() {
        let mut root = result_with_check("board", Check::PK_VALID, Some(true));
        root.add_child(result_with_check("batch", Check::PLAINTEXTS_VALID, None));

        assert!(root.ensure_complete().is_err());
    }

    #[test]
    fn incomplete_nested_child_is_rejected() {
        let mut root = result_with_check("board", Check::PK_VALID, Some(true));
        let mut child = result_with_check("batch", Check::MIX_VALID, Some(true));
        child.add_child(result_with_check("nested", Check::PLAINTEXTS_VALID, None));
        root.add_child(child);

        assert!(root.ensure_complete().is_err());
    }

    fn batches(batches: &[BatchNumber]) -> BTreeSet<BatchNumber> {
        batches.iter().cloned().collect()
    }

    fn checked_batches(
        ballots: &[BatchNumber],
        targets: &[BatchNumber],
        expected: Option<&[BatchNumber]>,
    ) -> VerificationResult {
        let mut root = VerificationResult::new("board");
        root.add_target(Check::BATCHES_COMPLETE);
        for batch in targets {
            let mut child = super::batch_verification_result(*batch);
            for item in child.targets.values_mut() {
                item.result = true;
            }
            root.add_child(child);
        }
        check_batches(&mut root, &batches(ballots), &batches(targets), expected);
        root
    }

    #[test]
    fn all_batches_with_targets_succeed() {
        let root = checked_batches(&[1, 2], &[1, 2], None);

        assert!(root.ensure_complete().is_ok());
    }

    #[test]
    fn batch_without_plaintexts_is_rejected() {
        let root = checked_batches(&[1, 2], &[1], None);

        assert!(root.children.contains_key("2"));
        assert!(root.children["2"].targets.values().all(|item| !item.result));
        assert!(root.ensure_complete().is_err());
    }

    #[test]
    fn board_without_batches_is_rejected() {
        let root = checked_batches(&[], &[], None);

        assert!(root.ensure_complete().is_err());
    }

    #[test]
    fn expected_batches_match_succeeds() {
        let root = checked_batches(&[1, 2], &[1, 2], Some(&[2, 1]));

        assert!(root.ensure_complete().is_ok());
    }

    #[test]
    fn missing_expected_batch_is_rejected() {
        let root = checked_batches(&[1, 2], &[1, 2], Some(&[1, 2, 3]));

        assert!(root.children.contains_key("3"));
        assert!(root.ensure_complete().is_err());
    }

    #[test]
    fn unexpected_batch_is_rejected() {
        let root = checked_batches(&[1, 2], &[1, 2], Some(&[1]));

        assert!(root.ensure_complete().is_err());
    }

    fn run_board<C: Ctx + 'static>(ctx: C, batches: usize) -> Vec<(Message, i64)> {
        let threshold = [1, 2];
        let test = create_protocol_test(3, &threshold, ctx.clone()).unwrap();
        let remote = Arc::new(Mutex::new(test.remote));
        let mut sessions: Vec<VectorSession<C>> = test
            .trustees
            .into_iter()
            .map(|t| VectorSession::new(t, Arc::clone(&remote)))
            .collect();

        let mut dkg_pk = None;
        for _ in 0..30 {
            sessions.iter_mut().for_each(|s| s.step());
            dkg_pk = sessions[0].get_dkg_public_key_nohash();
            if dkg_pk.is_some() {
                break;
            }
        }
        let dkg_pk = dkg_pk.unwrap();
        let pk_h = strand::hash::hash_to_array(&dkg_pk.strand_serialize().unwrap()).unwrap();
        let pk = PublicKey::from_element(&dkg_pk.pk, &ctx);

        let mut selected_trustees = [NULL_TRUSTEE; MAX_TRUSTEES];
        selected_trustees[0..threshold.len()].copy_from_slice(&threshold);
        let mut rng = ctx.get_rng();
        for batch in 1..=batches {
            let ballots: Vec<Ciphertext<C>> = (0..10)
                .map(|_| pk.encrypt(&ctx.encode(&ctx.rnd_plaintext(&mut rng)).unwrap()))
                .collect();
            let message = Message::ballots_msg(
                &test.cfg,
                batch,
                &Ballots::new(ballots),
                selected_trustees,
                PublicKeyHash(crate::util::hash_from_vec(&pk_h).unwrap()),
                &test.protocol_manager,
            )
            .unwrap();
            remote.lock().unwrap().add(message);
        }

        let decryptor = threshold[0] - 1;
        for _ in 0..30 {
            sessions.iter_mut().for_each(|s| s.step());
            let decrypted = (1..=batches)
                .filter(|b| {
                    sessions[decryptor]
                        .get_plaintexts_nohash(*b, decryptor)
                        .is_some()
                })
                .count();
            if decrypted == batches {
                break;
            }
        }

        let remote = remote.lock().unwrap();
        remote
            .messages
            .iter()
            .map(|m| (Message::strand_deserialize(&m.message).unwrap(), m.id))
            .collect()
    }

    fn verify_board<C: Ctx>(
        messages: Vec<(Message, i64)>,
        expected_batches: Option<&[BatchNumber]>,
    ) -> anyhow::Result<()> {
        let mut trustee: Trustee<C> = Trustee::new(
            "Verifier".to_string(),
            "board".to_string(),
            StrandSignatureSk::gen().unwrap(),
            strand::symm::gen_key(),
            None,
            None,
        );
        verify_messages(&mut trustee, "board", messages, expected_batches, None)
    }

    fn assert_incomplete(result: anyhow::Result<()>) {
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("required checks failed or were incomplete"),
            "{}",
            error
        );
    }

    #[test]
    fn verifier_requires_plaintexts_for_every_batch() {
        let messages = run_board(RistrettoCtx, 2);

        let copy = |messages: &Vec<(Message, i64)>| -> Vec<(Message, i64)> {
            messages
                .iter()
                .map(|(m, id)| (m.try_clone().unwrap(), *id))
                .collect()
        };

        assert!(verify_board::<RistrettoCtx>(copy(&messages), None).is_ok());
        assert!(verify_board::<RistrettoCtx>(copy(&messages), Some(&[1, 2])).is_ok());
        assert_incomplete(verify_board::<RistrettoCtx>(copy(&messages), Some(&[1])));
        assert_incomplete(verify_board::<RistrettoCtx>(
            copy(&messages),
            Some(&[1, 2, 3]),
        ));

        let without_plaintexts: Vec<(Message, i64)> = copy(&messages)
            .into_iter()
            .filter(|(m, _)| {
                !(m.statement.get_kind() == StatementType::Plaintexts
                    && m.statement.get_batch_number() == 2)
            })
            .collect();
        assert!(without_plaintexts.len() < messages.len());
        assert_incomplete(verify_board::<RistrettoCtx>(without_plaintexts, None));

        let without_batches: Vec<(Message, i64)> = copy(&messages)
            .into_iter()
            .filter(|(m, _)| m.statement.get_batch_number() == 0)
            .collect();
        assert_incomplete(verify_board::<RistrettoCtx>(without_batches, None));
    }

    /// A batch whose Ballots message is missing has no verification target;
    /// its mixes, decryption factors and plaintexts must still be required.
    #[test]
    fn verifier_requires_ballots_for_every_batch() {
        let messages = run_board(RistrettoCtx, 2);

        let without_ballots: Vec<(Message, i64)> = messages
            .iter()
            .filter(|(m, _)| {
                !(m.statement.get_kind() == StatementType::Ballots
                    && m.statement.get_batch_number() == 2)
            })
            .map(|(m, id)| (m.try_clone().unwrap(), *id))
            .collect();
        assert!(without_ballots.len() < messages.len());
        assert_incomplete(verify_board::<RistrettoCtx>(without_ballots, None));
    }

    /// The datalog verdict must depend on the verifier's own confirmation that
    /// it recomputed the plaintexts, not only on the published records.
    #[test]
    fn verified_requires_verifier_plaintexts_confirmation() {
        let messages = run_board(RistrettoCtx, 2);
        let cfg_message = messages
            .iter()
            .find(|m| m.0.statement.get_kind() == StatementType::Configuration)
            .unwrap();
        let cfg_bytes = cfg_message.0.artifact.as_ref().unwrap();
        let cfg = Configuration::<RistrettoCtx>::strand_deserialize(cfg_bytes).unwrap();

        let mut predicates = vec![];
        for (message, _) in &messages[1..] {
            let verified = message.verify(&cfg).unwrap();
            predicates.push(
                Predicate::from_statement::<RistrettoCtx>(
                    &verified.statement,
                    verified.signer_position,
                    &cfg,
                )
                .unwrap(),
            );
        }
        predicates.push(Predicate::get_verifier_bootstrap_predicate(&cfg).unwrap());

        let mut trustee: Trustee<RistrettoCtx> = Trustee::new(
            "Verifier".to_string(),
            "board".to_string(),
            StrandSignatureSk::gen().unwrap(),
            strand::symm::gen_key(),
            None,
            None,
        );
        let outputs = trustee.verify(messages).unwrap();
        let mut outputs_without_confirmation = vec![];
        for message in &outputs {
            let predicate =
                Predicate::from_statement::<RistrettoCtx>(&message.statement, VERIFIER_INDEX, &cfg)
                    .unwrap();
            predicates.push(predicate);
            if message.statement.get_kind() != StatementType::PlaintextsSigned
                || message.statement.get_batch_number() != 2
            {
                outputs_without_confirmation.push(predicate);
            }
        }
        let base: Vec<Predicate> = predicates[..predicates.len() - outputs.len()].to_vec();

        let (_, _, verified) = crate::verify::datalog::S.run(&predicates);
        assert_eq!(verified.len(), 2);

        let mut partial = base;
        partial.extend(outputs_without_confirmation);
        let (_, _, verified) = crate::verify::datalog::S.run(&partial);
        let batches: BTreeSet<BatchNumber> = verified.iter().map(|v| v.1).collect();
        assert_eq!(batches, BTreeSet::from([1]));
    }
}
