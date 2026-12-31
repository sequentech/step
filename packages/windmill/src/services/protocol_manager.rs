// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use b3::client::pgsql::{PgsqlB3Client, PgsqlConnectionParams};
use b3::messages::artifact::Shares;
use b3::messages::artifact::{Ballots, Channel, Configuration, DkgPublicKey, TrusteeShareData};
use b3::messages::message::Message;
use b3::messages::newtypes::BatchNumber;
use b3::messages::newtypes::PublicKeyHash;
use b3::messages::newtypes::{TrusteeSet, MAX_TRUSTEES, NULL_TRUSTEE};
use b3::messages::protocol_manager::{ProtocolManager, ProtocolManagerConfig};
use b3::messages::statement::{Statement, StatementType};
use b3::messages::trusted_board::{self, BoardConfigurationState, BoardReader, ReadBoard};
use deadpool_postgres::Transaction;
use strand::backend::ristretto::RistrettoCtx;
use strand::context::Ctx;
use strand::elgamal::Ciphertext;
use strand::serialization::StrandDeserialize;
use strand::serialization::StrandSerialize;
use strand::util::StrandError;

use anyhow::{anyhow, Context, Result};
use std::collections::HashSet;
use std::env;
use std::marker::PhantomData;
use tracing::{event, info, instrument, Level};

use crate::services::vault;
use b3::client::pgsql::B3MessageRow;
use electoral_log::BoardClient;
use immudb_rs::{sql_value::Value, Client, NamedParam, SqlValue};
use strand::signature::{StrandSignaturePk, StrandSignatureSk};

pub fn get_protocol_manager_secret_path(board_name: &str) -> String {
    format!("boards/{board_name}/protocol-manager")
}

#[instrument(skip(hasura_transaction), err)]
pub async fn create_protocol_manager_keys(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    board_name: &str,
) -> Result<()> {
    // create protocol manager keys
    let protocol_manager = gen_protocol_manager::<RistrettoCtx>()?;
    // save protocol manager keys in vault
    let protocol_config = serialize_protocol_manager::<RistrettoCtx>(&protocol_manager)?;
    let protocol_key = get_protocol_manager_secret_path(board_name);
    vault::save_secret(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        &protocol_key,
        &protocol_config,
    )
    .await?;
    Ok(())
}

#[instrument(skip_all)]
pub fn gen_protocol_manager<C: Ctx>() -> Result<ProtocolManager<C>> {
    let pmkey: StrandSignatureSk = StrandSignatureSk::gen().map_err(|err| anyhow!("{:?}", err))?;
    let pm: ProtocolManager<C> = ProtocolManager {
        signing_key: pmkey,
        phantom: PhantomData,
    };

    Ok(pm)
}

#[instrument(skip_all)]
pub fn serialize_protocol_manager<C: Ctx>(pm: &ProtocolManager<C>) -> Result<String> {
    let pmc = ProtocolManagerConfig::from(&pm);
    toml::to_string(&pmc).map_err(|err| anyhow!("{:?}", err))
}

#[instrument(skip_all)]
pub fn deserialize_protocol_manager<C: Ctx>(contents: String) -> Result<ProtocolManager<C>> {
    let pmc: ProtocolManagerConfig = toml::from_str(&contents)
        .map_err(|err| anyhow!("Error parsing protocol manager config: {}", err.message()))?;
    let pmkey = pmc.get_signing_key().map_err(|err| anyhow!("{:?}", err))?;
    Ok(ProtocolManager::new(pmkey))
}

#[instrument(err, skip_all)]
async fn init<C: Ctx>(
    b3_client: &mut PgsqlB3Client,
    configuration: Configuration<C>,
    pm: ProtocolManager<C>,
    board_name: &str,
) -> Result<()> {
    let message = Message::bootstrap_msg(&configuration, &pm)?;
    info!("Adding configuration to the board..");
    b3_client
        .insert_configuration::<C>(board_name, message)
        .await
}

#[instrument(skip(pm), err)]
pub async fn add_config_to_board<C: Ctx>(
    threshold: usize,
    board_name: &str,
    trustee_pks: Vec<StrandSignaturePk>,
    pm: ProtocolManager<C>,
) -> Result<()> {
    let configuration = Configuration::<C>::new(
        0,
        StrandSignaturePk::from_sk(&pm.signing_key)?,
        trustee_pks,
        threshold,
        PhantomData,
    );

    // let mut board_client = get_board_client().await?;
    let mut client = get_b3_pgsql_client().await?;

    init(&mut client, configuration, pm, board_name).await
}

/// The board's agreed election public key, or `None` while the keys ceremony
/// is still running.
#[instrument(err)]
pub async fn get_board_public_key<C: Ctx>(
    board_name: &str,
    manager: &StrandSignaturePk,
) -> Result<Option<C::E>> {
    let board = get_b3_pgsql_client().await?;
    let messages = convert_b3(&board.get_messages(board_name, -1).await?)?;
    let config = trusted_board::verify_board::<C>(&messages, manager)?;
    agreed_board_public_key(&messages, &config)
}

/// The agreed public key of a verified board. `None` while some configured
/// trustee hasn't posted its key statement yet: the ceremony is still running,
/// which is not an error. Once every trustee has posted and the statements
/// still don't agree, they never will, so that is an error.
pub fn agreed_board_public_key<C: Ctx>(
    messages: &[Message],
    config: &Configuration<C>,
) -> Result<Option<C::E>> {
    let Some(message) = trusted_board::agreed_public_key(messages, config) else {
        if public_key_statements_pending(messages, config) {
            return Ok(None);
        }
        return Err(anyhow!(
            "Public key agreement is incomplete: every trustee posted a key statement and they don't agree"
        ));
    };
    let bytes = message
        .artifact
        .as_ref()
        .ok_or(anyhow!("Public key artifact missing"))?;
    Ok(Some(DkgPublicKey::<C>::strand_deserialize(bytes)?.pk))
}

/// Whether some configured trustee hasn't posted a public key statement yet.
fn public_key_statements_pending<C: Ctx>(messages: &[Message], config: &Configuration<C>) -> bool {
    config.trustees.iter().any(|trustee| {
        !messages.iter().any(|message| {
            &message.sender.pk == trustee
                && matches!(
                    message.statement,
                    Statement::PublicKey(..) | Statement::PublicKeySigned(..)
                )
        })
    })
}

pub async fn check_configuration_exists(
    board_name: &str,
    manager: &StrandSignaturePk,
) -> Result<BoardConfigurationState<RistrettoCtx>> {
    let board = get_b3_pgsql_client().await?;
    let messages = convert_b3(&board.get_messages(board_name, -1).await?)?;
    Ok(trusted_board::configuration_state(&messages, manager))
}

#[instrument(err)]
pub async fn get_board_public_key_messages(
    board_name: &str,
    manager: &StrandSignaturePk,
) -> Result<Vec<Message>> {
    let board = get_b3_pgsql_client().await?;

    let valid_statements = vec![
        StatementType::Configuration,
        StatementType::ConfigurationSigned,
        StatementType::Channel,
        StatementType::ChannelsAllSigned,
        StatementType::Shares,
        StatementType::PublicKey,
        StatementType::PublicKeySigned,
    ];

    let b3 = board.get_messages(board_name, -1).await?;
    let messages = convert_b3(&b3)?;
    trusted_board::verify_board::<RistrettoCtx>(&messages, manager)?;

    let filtered_messages: Vec<Message> = messages
        .into_iter()
        .filter(|message| valid_statements.contains(&message.statement.get_kind()))
        .collect();

    Ok(filtered_messages)
}

#[instrument(err)]
pub async fn get_trustee_encrypted_private_key<C: Ctx>(
    board_name: &str,
    trustee_pub_key: &StrandSignaturePk,
    manager: &StrandSignaturePk,
) -> Result<TrusteeShareData<C>> {
    let board = get_b3_pgsql_client().await?;

    let messages = convert_b3(&board.get_messages(board_name, -1).await?)?;
    trusted_board::verify_board::<C>(&messages, manager)?;
    let channel_message = messages
        .iter()
        .find(|message| {
            message.sender.pk == *trustee_pub_key
                && message.statement.get_kind() == StatementType::Channel
        })
        .ok_or(anyhow!("Trustee channel not found"))?;
    let shares: Result<Vec<Shares<C>>> = messages
        .iter()
        .filter(|m| m.statement.get_kind() == StatementType::Shares)
        .map(|m| {
            Ok(Shares::<C>::strand_deserialize(
                m.artifact
                    .as_ref()
                    .ok_or(anyhow!("Shares missing artifact bytes"))?,
            )?)
        })
        .collect();
    let channel_bytes = channel_message.artifact.as_ref().with_context(|| {
        format!(
            "Artifact missing on Private Key message on board {}",
            board_name
        )
    })?;
    let channel =
        Channel::<C>::strand_deserialize(&channel_bytes).map_err(|err| anyhow!("{:?}", err))?;

    let ret = TrusteeShareData {
        channel,
        shares: shares?,
    };

    Ok(ret)

    // Ok(channel.encrypted_channel_sk)
}

#[instrument(skip_all, err)]
pub fn get_configuration<C: Ctx>(
    messages: &[Message],
    manager: &StrandSignaturePk,
) -> Result<Configuration<C>> {
    trusted_board::verify_board(messages, manager)
}

#[instrument(skip_all, err)]
pub fn get_public_key_hash<C: Ctx>(
    messages: &[Message],
    configuration: &Configuration<C>,
) -> Result<PublicKeyHash> {
    let message = trusted_board::agreed_public_key(messages, configuration)
        .ok_or(anyhow!("Public key agreement is incomplete"))?;
    Ok(PublicKeyHash(strand::hash::hash_to_array(
        message
            .artifact
            .as_ref()
            .ok_or(anyhow!("Public key artifact missing"))?,
    )?))
}

#[instrument(skip_all)]
pub fn generate_trustee_set<C: Ctx>(
    configuration: &Configuration<C>,
    trustee_pks: Vec<StrandSignaturePk>,
) -> TrusteeSet {
    let mut selected_trustees: TrusteeSet = [NULL_TRUSTEE; MAX_TRUSTEES];
    let trustee_ids: Vec<usize> = trustee_pks
        .into_iter()
        .map(|trustee_pk| {
            let position = configuration
                .trustees
                .clone()
                .into_iter()
                .position(|trustee| trustee == trustee_pk);
            match position {
                Some(value) => value + 1,
                None => NULL_TRUSTEE,
            }
        })
        .collect();
    for i in 0..trustee_ids.len() {
        selected_trustees[i] = trustee_ids[i];
    }
    event!(Level::INFO, "TrusteeSet: {:?}", selected_trustees);
    selected_trustees
}

#[instrument(skip_all, err)]
pub fn convert_b3(b3: &Vec<B3MessageRow>) -> Result<Vec<Message>> {
    let messages: Vec<Message> = b3
        .iter()
        .map(|board_message| Message::strand_deserialize(&board_message.message))
        .collect::<Result<Vec<_>, StrandError>>()?;
    Ok(messages)
}

#[instrument(err)]
pub async fn get_protocol_manager<C: Ctx>(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: Option<&str>,
    board_name: &str,
) -> Result<ProtocolManager<C>> {
    let protocol_manager_key = get_protocol_manager_secret_path(board_name);
    let protocol_manager_data = vault::read_secret(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &protocol_manager_key,
    )
    .await?
    .ok_or(anyhow!("protocol manager secret not found"))?;
    deserialize_protocol_manager::<C>(protocol_manager_data)
}

#[instrument(skip(b3_client), err)]
pub async fn get_b3<C: Ctx>(
    board_name: &str,
    b3_client: &mut PgsqlB3Client,
) -> Result<Vec<Message>> {
    let b3 = b3_client.get_messages(board_name, -1).await?;
    let messages: Vec<Message> = convert_b3(&b3)?;
    Ok(messages)
}

#[instrument(
    skip(
        posted_ballots_batches,
        configuration,
        public_key_hash,
        selected_trustees,
        ballots,
        b3_client
    ),
    err
)]
pub async fn add_ballots_to_board<C: Ctx>(
    pm: &ProtocolManager<C>,
    b3_client: &mut PgsqlB3Client,
    board_name: &str,
    posted_ballots_batches: &HashSet<BatchNumber>,
    configuration: &Configuration<C>,
    public_key_hash: PublicKeyHash,
    selected_trustees: TrusteeSet,
    ballots: Vec<Ciphertext<C>>,
    batch: BatchNumber,
) -> Result<()> {
    if posted_ballots_batches.contains(&batch) {
        event!(
            Level::INFO,
            "Not adding Ballot to board {} as it already exists for batch {}",
            board_name,
            batch
        );
        return Ok(());
    }

    let ballots_len = ballots.len();

    let message = Message::ballots_msg::<C, ProtocolManager<C>>(
        configuration,
        batch,
        &Ballots::<C>::new(ballots),
        selected_trustees,
        public_key_hash,
        pm,
    )?;
    info!(
        "Adding configuration to the board for batch {} and number of ballots {}",
        batch, ballots_len
    );
    b3_client.insert_ballots::<C>(board_name, message).await
}

#[instrument(err)]
pub async fn get_board_client() -> Result<BoardClient> {
    let username = env::var("IMMUDB_USER").context("IMMUDB_USER must be set")?;
    let password = env::var("IMMUDB_PASSWORD").context("IMMUDB_PASSWORD must be set")?;
    let server_url = env::var("IMMUDB_SERVER_URL").context("IMMUDB_SERVER_URL must be set")?;

    let board_client = BoardClient::new(&server_url, &username, &password).await?;

    Ok(board_client)
}

#[instrument(err)]
pub async fn get_b3_pgsql_client() -> Result<PgsqlB3Client> {
    let username = env::var("B3_PG_USER").context("B3_PG_USER must be set")?;
    let password = env::var("B3_PG_PASSWORD").context("B3_PG_PASSWORD must be set")?;
    let host = env::var("B3_PG_HOST").context("B3_PG_HOST must be set")?;
    let port = env::var("B3_PG_PORT").context("B3_PG_PORT must be set")?;
    let database = env::var("B3_PG_DATABASE").context("B3_PG_DATABASE must be set")?;

    let port: u32 = port.parse::<u32>()?;

    let c = PgsqlConnectionParams::new(&host, port, &username, &password);
    let c_db = c.with_database(&database);
    let client = PgsqlB3Client::new(&c_db).await?;

    Ok(client)
}

#[instrument(err)]
pub async fn get_immudb_client() -> Result<Client> {
    let username = env::var("IMMUDB_USER").context("IMMUDB_USER must be set")?;
    let password = env::var("IMMUDB_PASSWORD").context("IMMUDB_PASSWORD must be set")?;
    let server_url = env::var("IMMUDB_SERVER_URL").context("IMMUDB_SERVER_URL must be set")?;

    let mut client = Client::new(&server_url, &username, &password).await?;
    client.login().await?;

    Ok(client)
}

pub fn create_named_param(name: String, value: Value) -> NamedParam {
    NamedParam {
        name,
        value: Some(SqlValue { value: Some(value) }),
    }
}

pub fn get_event_board(tenant_id: &str, election_event_id: &str, slug: &str) -> String {
    let tenant: String = tenant_id
        .to_string()
        .chars()
        .filter(|&c| c != '-')
        .take(17)
        .collect();
    format!("{}tenant{}event{}", slug, tenant, election_event_id)
        .chars()
        .filter(|&c| c != '-')
        .collect()
}

pub fn get_election_board(tenant_id: &str, election_id: &str, slug: &str) -> String {
    let tenant: String = tenant_id
        .to_string()
        .chars()
        .filter(|&c| c != '-')
        .take(17)
        .collect();
    format!("{}tenant{}election{}", slug, tenant, election_id)
        .chars()
        .filter(|&c| c != '-')
        .collect()
}

pub fn convert_board_messages(board_messages: &Vec<B3MessageRow>) -> Result<Vec<Message>> {
    let messages: Vec<Message> = board_messages
        .iter()
        .map(|m| Message::strand_deserialize(&m.message))
        .collect::<Result<Vec<_>, StrandError>>()?;
    Ok(messages)
}

/// A source of board rows a page at a time, in id order.
pub trait BoardPages {
    /// The next `limit` rows after `last_id`.
    fn page_after(
        &self,
        last_id: i64,
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Vec<B3MessageRow>>> + Send;
}

/// A board's rows from the bulletin board database.
pub struct DatabaseBoardPages<'a> {
    pub client: &'a PgsqlB3Client,
    pub board_name: &'a str,
}

impl BoardPages for DatabaseBoardPages<'_> {
    async fn page_after(&self, last_id: i64, limit: usize) -> Result<Vec<B3MessageRow>> {
        self.client
            .get_messages_page(self.board_name, last_id, limit)
            .await
    }
}

/// Whether a tally keeps a verified board message whole. Its later steps
/// read the artifacts of the key, ballots and results messages and the
/// statements of the results' signatures; of every other message only what
/// its `MessageSummary` holds.
pub fn tally_keeps_message(message: &Message) -> bool {
    matches!(
        message.statement,
        Statement::Configuration(..)
            | Statement::PublicKey(..)
            | Statement::PublicKeySigned(..)
            | Statement::Ballots(..)
            | Statement::Plaintexts(..)
            | Statement::PlaintextsSigned(..)
    )
}

/// Reads every row of a board in id order and verifies it as
/// `trusted_board::verify_board` does, with the same result and error, a
/// page of `page_size` rows at a time: each page is deserialized and verified
/// on `pool` while the next one is read, and dropped once verified, keeping
/// whole only the messages `retain` selects. Returns the ids of all the rows,
/// in order, with the read board.
pub async fn read_verified_board<P, R>(
    pages: &P,
    manager: StrandSignaturePk,
    retain: R,
    page_size: usize,
    pool: &'static rayon::ThreadPool,
) -> Result<(Vec<i64>, ReadBoard<RistrettoCtx>)>
where
    P: BoardPages,
    R: Fn(&Message) -> bool + Send + Sync + 'static,
{
    let mut reader = BoardReader::<RistrettoCtx, R>::new(manager, retain);
    let mut ids: Vec<i64> = Vec::new();
    let mut page = pages.page_after(-1, page_size).await?;
    loop {
        let last_id = page.last().map(|row| row.id);
        let is_last_page = page.len() < page_size;
        ids.extend(page.iter().map(|row| row.id));
        let span = tracing::Span::current();
        let verifying = tokio::task::spawn_blocking(move || {
            span.in_scope(|| {
                reader.push_page(
                    page.iter().map(|row| row.message.as_slice()).collect(),
                    pool,
                );
                reader
            })
        });
        let next = match (is_last_page, last_id) {
            (false, Some(last_id)) => Some(pages.page_after(last_id, page_size).await),
            _ => None,
        };
        reader = verifying
            .await
            .map_err(|error| anyhow!("Board verification did not complete: {error}"))?;
        match next {
            Some(next) => page = next?,
            None => break,
        }
    }
    Ok((ids, reader.finish()?))
}

pub async fn get_board_messages<C: Ctx>(
    board_name: &str,
    b3_client: &PgsqlB3Client,
) -> Result<Vec<Message>> {
    let board_messages = b3_client.get_messages(board_name, -1).await?;
    let messages: Vec<Message> = convert_board_messages(&board_messages)?;
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use b3::messages::newtypes::{ChannelsHashes, SharesHashes};

    struct Board {
        trustees: Vec<ProtocolManager<RistrettoCtx>>,
        configuration: Configuration<RistrettoCtx>,
        messages: Vec<Message>,
    }

    fn board() -> Board {
        let manager = gen_protocol_manager::<RistrettoCtx>().unwrap();
        let trustees: Vec<_> = (0..3)
            .map(|_| gen_protocol_manager::<RistrettoCtx>().unwrap())
            .collect();
        let configuration = Configuration::<RistrettoCtx>::new(
            0,
            StrandSignaturePk::from_sk(&manager.signing_key).unwrap(),
            trustees
                .iter()
                .map(|trustee| StrandSignaturePk::from_sk(&trustee.signing_key).unwrap())
                .collect(),
            2,
            PhantomData,
        );
        let messages = vec![Message::bootstrap_msg(&configuration, &manager).unwrap()];
        Board {
            trustees,
            configuration,
            messages,
        }
    }

    fn post_public_key(board: &mut Board, trustee: usize, artifact: bool) {
        post_public_key_with_shares(board, trustee, artifact, 1);
    }

    /// A public key statement whose shares hashes are all `shares`: statements
    /// with different values disagree.
    fn post_public_key_with_shares(board: &mut Board, trustee: usize, artifact: bool, shares: u8) {
        let public_key = DkgPublicKey::new(RistrettoCtx.generator().clone(), vec![]);
        let message = Message::public_key_msg(
            &board.configuration,
            &public_key,
            &SharesHashes([[shares; 64]; MAX_TRUSTEES]),
            &ChannelsHashes([[2; 64]; MAX_TRUSTEES]),
            artifact,
            &board.trustees[trustee],
        )
        .unwrap();
        board.messages.push(message);
    }

    /// A board's rows, served a page at a time, failing at `fail_after` if set.
    struct RowPages {
        rows: Vec<B3MessageRow>,
        fail_after: Option<i64>,
    }

    impl BoardPages for RowPages {
        async fn page_after(&self, last_id: i64, limit: usize) -> Result<Vec<B3MessageRow>> {
            if self
                .fail_after
                .is_some_and(|fail_after| last_id >= fail_after)
            {
                return Err(anyhow!("page after {last_id} could not be read"));
            }
            Ok(self
                .rows
                .iter()
                .filter(|row| row.id > last_id)
                .take(limit)
                .map(|row| B3MessageRow {
                    id: row.id,
                    created: row.created,
                    sender_pk: row.sender_pk.clone(),
                    statement_timestamp: row.statement_timestamp,
                    statement_kind: row.statement_kind.clone(),
                    batch: row.batch,
                    mix_number: row.mix_number,
                    message: row.message.clone(),
                    version: row.version.clone(),
                })
                .collect())
        }
    }

    /// A configured board with the key ceremony's and a few results' messages.
    fn rows_of(messages: &[Message]) -> Vec<B3MessageRow> {
        messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                let mut row = B3MessageRow::try_from(message.try_clone().unwrap()).unwrap();
                // Ids with gaps, as a board's can have.
                row.id = 10 + 3 * index as i64;
                row
            })
            .collect()
    }

    fn full_board() -> Board {
        let mut board = board();
        post_public_key(&mut board, 0, true);
        post_public_key(&mut board, 1, false);
        post_public_key(&mut board, 2, false);
        for trustee in 0..3 {
            board.messages.push(
                Message::configuration_msg(&board.configuration, &board.trustees[trustee]).unwrap(),
            );
        }
        board
    }

    async fn read(
        pages: &RowPages,
        manager: &StrandSignaturePk,
        page_size: usize,
    ) -> Result<(Vec<i64>, ReadBoard<RistrettoCtx>)> {
        read_verified_board(
            pages,
            manager.clone(),
            tally_keeps_message,
            page_size,
            crate::services::cpu_bound::board_verification_pool()?,
        )
        .await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_board_read_by_pages_is_the_board_read_whole() {
        let board = full_board();
        let rows = rows_of(&board.messages);
        let manager = board.configuration.protocol_manager.clone();
        let expected = trusted_board::verify_board::<RistrettoCtx>(&board.messages, &manager)
            .unwrap()
            .strand_serialize()
            .unwrap();
        let pages = RowPages {
            rows,
            fail_after: None,
        };
        for page_size in [1, 2, 3, 7, 100] {
            let (ids, read) = read(&pages, &manager, page_size).await.unwrap();
            assert_eq!(ids, pages.rows.iter().map(|row| row.id).collect::<Vec<_>>());
            assert_eq!(read.configuration.strand_serialize().unwrap(), expected);
            assert_eq!(
                read.summaries,
                board
                    .messages
                    .iter()
                    .map(trusted_board::MessageSummary::from)
                    .collect::<Vec<_>>()
            );
            let kept: Vec<Vec<u8>> = board
                .messages
                .iter()
                .filter(|message| tally_keeps_message(message))
                .map(|message| message.strand_serialize().unwrap())
                .collect();
            assert_eq!(
                read.retained
                    .iter()
                    .map(|message| message.strand_serialize().unwrap())
                    .collect::<Vec<_>>(),
                kept
            );
            // The ballots dump and the results read the key from what is kept.
            assert!(get_public_key_hash(&read.retained, &read.configuration).is_ok());
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_board_read_by_pages_fails_as_the_board_read_whole() {
        let board = full_board();
        let manager = board.configuration.protocol_manager.clone();
        for position in 0..board.messages.len() {
            let mut messages: Vec<Message> = board
                .messages
                .iter()
                .map(|message| message.try_clone().unwrap())
                .collect();
            messages[position].sender.pk = board.configuration.trustees[position % 3].clone();
            let expected = trusted_board::verify_board::<RistrettoCtx>(&messages, &manager);
            let pages = RowPages {
                rows: rows_of(&messages),
                fail_after: None,
            };
            for page_size in [1, 2, 5] {
                let actual = read(&pages, &manager, page_size).await;
                match &expected {
                    Ok(_) => assert!(actual.is_ok()),
                    Err(expected) => assert_eq!(
                        actual.err().unwrap().to_string(),
                        expected.to_string(),
                        "position {position}, page size {page_size}"
                    ),
                }
            }
        }
        // A row that does not deserialize fails the read as it failed the
        // conversion of the whole board.
        let mut rows = rows_of(&board.messages);
        rows[4].message = vec![1, 2, 3];
        let expected = convert_board_messages(&rows).err().unwrap().to_string();
        let pages = RowPages {
            rows,
            fail_after: None,
        };
        assert_eq!(
            read(&pages, &manager, 2).await.err().unwrap().to_string(),
            expected
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_that_cannot_be_read_fails_the_read() {
        let board = full_board();
        let manager = board.configuration.protocol_manager.clone();
        let rows = rows_of(&board.messages);
        let pages = RowPages {
            fail_after: Some(rows[3].id),
            rows,
        };
        let error = read(&pages, &manager, 2).await.err().unwrap();
        assert!(error.to_string().contains("could not be read"), "{error}");
    }

    #[test]
    fn public_key_is_pending_while_a_trustee_has_not_posted() {
        let mut board = board();
        let pending = agreed_board_public_key(&board.messages, &board.configuration)
            .expect("no key statement yet is not an error");
        assert!(pending.is_none());

        post_public_key(&mut board, 0, true);
        post_public_key(&mut board, 1, false);
        let pending = agreed_board_public_key(&board.messages, &board.configuration)
            .expect("a trustee still to post is not an error");
        assert!(pending.is_none());
    }

    #[test]
    fn public_key_is_returned_once_every_trustee_agrees() {
        let mut board = board();
        post_public_key(&mut board, 0, true);
        post_public_key(&mut board, 1, false);
        post_public_key(&mut board, 2, false);

        let key = agreed_board_public_key(&board.messages, &board.configuration)
            .expect("an agreed key is not an error");
        assert!(key.is_some());
    }

    #[test]
    fn disagreeing_public_key_statements_are_an_error() {
        let mut board = board();
        post_public_key(&mut board, 0, true);
        post_public_key(&mut board, 1, false);
        post_public_key_with_shares(&mut board, 2, false, 3);

        let error = agreed_board_public_key(&board.messages, &board.configuration)
            .expect_err("statements that can never agree are an error");
        assert!(error.to_string().contains("agreement is incomplete"));
    }

    #[test]
    fn a_key_without_the_first_trustees_artifact_is_an_error() {
        let mut board = board();
        post_public_key(&mut board, 0, false);
        post_public_key(&mut board, 1, true);
        post_public_key(&mut board, 2, false);

        assert!(agreed_board_public_key(&board.messages, &board.configuration).is_err());
    }

    #[test]
    fn configuration_must_match_the_vault_manager_key() {
        let board = board();
        let other_manager = gen_protocol_manager::<RistrettoCtx>().unwrap();
        let other_manager_pk = StrandSignaturePk::from_sk(&other_manager.signing_key).unwrap();

        assert!(get_configuration::<RistrettoCtx>(
            &board.messages,
            &board.configuration.protocol_manager
        )
        .is_ok());
        assert!(get_configuration::<RistrettoCtx>(&board.messages, &other_manager_pk).is_err());
    }

    #[test]
    fn board_with_a_message_from_an_untrusted_sender_is_rejected() {
        let mut board = board();
        let untrusted = gen_protocol_manager::<RistrettoCtx>().unwrap();
        board
            .messages
            .push(Message::configuration_msg(&board.configuration, &untrusted).unwrap());

        assert!(get_configuration::<RistrettoCtx>(
            &board.messages,
            &board.configuration.protocol_manager
        )
        .is_err());
    }

    #[test]
    fn public_key_requires_every_configured_trustee_to_agree() {
        let mut board = board();
        post_public_key(&mut board, 0, true);
        post_public_key(&mut board, 1, false);
        assert!(get_public_key_hash(&board.messages, &board.configuration).is_err());

        post_public_key(&mut board, 2, false);
        assert!(get_public_key_hash(&board.messages, &board.configuration).is_ok());
    }

    #[test]
    fn public_key_artifact_must_come_from_the_first_trustee() {
        let mut board = board();
        post_public_key(&mut board, 0, false);
        post_public_key(&mut board, 1, true);
        post_public_key(&mut board, 2, false);

        assert!(get_public_key_hash(&board.messages, &board.configuration).is_err());
    }
}

#[cfg(test)]
mod logging_tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::fmt::format::FmtSpan;

    #[derive(Clone, Default)]
    struct LogBuffer(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for LogBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if let Ok(mut buffer) = self.0.lock() {
                buffer.extend_from_slice(bytes);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl LogBuffer {
        fn contents(&self) -> String {
            self.0
                .lock()
                .map(|buffer| String::from_utf8_lossy(&buffer).into_owned())
                .unwrap_or_default()
        }
    }

    fn with_captured_logs<T>(run: impl FnOnce() -> T) -> (T, String) {
        let logs = LogBuffer::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(Level::TRACE)
            .with_span_events(FmtSpan::NEW)
            .with_writer(move || writer.clone())
            .finish();
        let output = tracing::subscriber::with_default(subscriber, run);
        (output, logs.contents())
    }

    fn serialized_protocol_manager() -> (String, String) {
        let pm = gen_protocol_manager::<RistrettoCtx>().expect("protocol manager");
        let contents = serialize_protocol_manager::<RistrettoCtx>(&pm).expect("serialized");
        let signing_key = ProtocolManagerConfig::from(&pm).signing_key;
        (contents, signing_key)
    }

    #[test]
    fn deserialize_protocol_manager_does_not_log_signing_key() {
        let (contents, signing_key) = serialized_protocol_manager();

        let (result, logs) =
            with_captured_logs(|| deserialize_protocol_manager::<RistrettoCtx>(contents));

        assert!(result.is_ok());
        assert!(logs.contains("deserialize_protocol_manager"), "{logs}");
        assert!(!logs.contains(&signing_key), "signing key in logs: {logs}");
    }

    #[test]
    fn deserialize_protocol_manager_error_omits_contents() {
        let (contents, signing_key) = serialized_protocol_manager();
        let truncated = contents.trim_end().trim_end_matches('"').to_string();

        let (result, logs) =
            with_captured_logs(|| deserialize_protocol_manager::<RistrettoCtx>(truncated));

        let error = result.expect_err("invalid protocol manager config");
        let error = format!("{error:?}");
        assert!(
            !error.contains(&signing_key),
            "signing key in error: {error}"
        );
        assert!(logs.contains("deserialize_protocol_manager"), "{logs}");
        assert!(!logs.contains(&signing_key), "signing key in logs: {logs}");
    }
}
