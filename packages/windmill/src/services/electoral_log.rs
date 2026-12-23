// SPDX-FileCopyrightText: 2024 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::celery_app::get_celery_app;
use crate::services::database::PgConfig;
use crate::services::insert_cast_vote::hash_voter_id;
use crate::services::protocol_manager::get_event_board;
use crate::services::protocol_manager::get_protocol_manager;
use crate::services::protocol_manager::{create_named_param, get_board_client, get_immudb_client};
use crate::services::vault;
use crate::tasks::electoral_log::{
    enqueue_electoral_log_event, LogEventBody, LogEventInput, LogMessageType,
};
use crate::types::resources::{Aggregate, DataList, OrderDirection, TotalAggregate};
use anyhow::{anyhow, Context, Result};
use b3::messages::message::{self, Signer as _};
use base64::engine::general_purpose;
use base64::Engine;
use deadpool_postgres::Transaction;
use electoral_log::assign_value;
use electoral_log::messages::message::Message;
use electoral_log::messages::message::SigningData;
use electoral_log::messages::newtypes::ErrorMessageString;
use electoral_log::messages::newtypes::KeycloakEventTypeString;
use electoral_log::messages::newtypes::*;
use electoral_log::messages::statement::StatementHead;
use electoral_log::ElectoralLogMessage;
use immudb_rs::{sql_value::Value, Client, NamedParam, Row, SqlValue, TxMode};
use sequent_core::ballot::VotingStatusChannel;
use sequent_core::serialization::base64::{Base64Deserialize, Base64Serialize};
use sequent_core::serialization::deserialize_with_path::{deserialize_str, deserialize_value};
use sequent_core::services::date::ISO8601;
use sequent_core::types::keycloak::{User, AREA_ID_ATTR_NAME, AUTHORIZED_ELECTION_IDS_NAME};
use sequent_core::util::retry::retry_with_exponential_backoff;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use strand::backend::ristretto::RistrettoCtx;
use strand::hash::HashWrapper;
use strand::serialization::StrandDeserialize;
use strand::signature::StrandSignatureSk;
use strum_macros::{Display, EnumString, ToString};
use tempfile::NamedTempFile;
use tokio_stream::{Stream, StreamExt};
use tracing::{event, info, instrument, Level};
pub struct ElectoralLog {
    pub(crate) sd: SigningData,
    pub(crate) elog_database: String,
}

impl ElectoralLog {
    #[instrument(err, name = "ElectoralLog::new")]
    pub async fn new(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id_opt: Option<&str>,
        elog_database: &str,
    ) -> Result<Self> {
        let election_event_id =
            election_event_id_opt.ok_or(anyhow!("Election event id is required"))?;

        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;

        Ok(ElectoralLog {
            sd: SigningData::new(
                protocol_manager.get_signing_key().clone(),
                "",
                protocol_manager.get_signing_key().clone(),
            ),
            elog_database: elog_database.to_string(),
        })
    }

    #[instrument(skip(sender_sk), err)]
    pub async fn new_from_sk(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        elog_database: &str,
        sender_sk: &StrandSignatureSk,
    ) -> Result<Self> {
        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;
        let system_sk = protocol_manager.get_signing_key().clone();

        Ok(ElectoralLog {
            sd: SigningData::new(sender_sk.clone(), "", system_sk),
            elog_database: elog_database.to_string(),
        })
    }

    /// Returns an electoral log whose posts will have the given voter
    /// as the signing sender, as well as the system signer.
    ///
    /// The sender signing private key is obtained from the vault.
    ///
    /// We need to pass in the log database because the vault
    /// will post a public key message if it needs to generates
    /// a signing key.
    #[instrument(skip(voter_signing_key), err)]
    pub async fn for_voter(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        event_id: &str,
        user_id: &str,
        voter_signing_key: &Option<StrandSignatureSk>,
    ) -> Result<Self> {
        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(event_id),
            elog_database,
        )
        .await?;
        let system_sk = protocol_manager.get_signing_key().clone();

        let sk = voter_signing_key.clone().unwrap_or(system_sk.clone());

        Ok(ElectoralLog {
            sd: SigningData::new(sk, user_id, system_sk),
            elog_database: elog_database.to_string(),
        })
    }

    /// Returns an electoral log whose posts will have the given admin
    /// user as the signing sender, as well as the system signer.
    ///
    /// The sender signing private key is obtained from the vault.
    ///
    /// We need to pass in the log database because the vault
    /// will post a public key message if it needs to generates
    /// a signing key.
    #[instrument(err)]
    pub async fn for_admin_user(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        election_event_id: &str,
        user_id: &str,
        username: Option<String>,
        elections_ids: Option<String>,
        user_area_id: Option<String>,
    ) -> Result<Self> {
        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;
        let system_sk = protocol_manager.get_signing_key().clone();

        let sk = vault::get_admin_user_signing_key(
            hasura_transaction,
            elog_database,
            tenant_id,
            user_id,
            username,
            elections_ids,
            user_area_id,
        )
        .await?;

        Ok(ElectoralLog {
            sd: SigningData::new(sk, "", system_sk),
            elog_database: elog_database.to_string(),
        })
    }

    /// Posts a voter's public key
    #[instrument(err)]
    pub async fn post_voter_pk(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        event_id: &str,
        user_id: &str,
        pk_der_b64: &str,
        area_id: &str,
    ) -> Result<()> {
        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(event_id),
            elog_database,
        )
        .await?;
        let system_sk = protocol_manager.get_signing_key().clone();
        let sd = SigningData::new(system_sk.clone(), "", system_sk.clone());

        let pseudonym = hash_voter_id(&user_id)?;
        let message = Message::voter_public_key_message(
            TenantIdString(tenant_id.to_string()),
            EventIdString(event_id.to_string()),
            PseudonymHash(HashWrapper::new(pseudonym)),
            PublicKeyDerB64(pk_der_b64.to_string()),
            &sd,
            Some(user_id.to_string()),
            None, /* username */
            Some(area_id.to_string()),
        )?;
        let board_message: ElectoralLogMessage = (&message).try_into().with_context(|| {
            "Error converting Message::cast_vote_message into ElectoralLogMessage"
        })?;
        let input = LogEventInput {
            election_event_id: event_id.to_string(),
            message_type: LogMessageType::Internal,
            attempts: 0,
            retry_at: None,
            user_id: Some(user_id.to_string()),
            username: None,
            tenant_id: tenant_id.to_string(),
            body: LogEventBody::Plain(
                serde_json::to_string(&board_message)
                    .with_context(|| "Error serializing ElectoralLogMessage")?,
            ),
        };

        let celery_app = get_celery_app().await;
        celery_app
            .send_task(enqueue_electoral_log_event::new(input))
            .await?;
        Ok(())
    }

    /// Posts an admin user's public key
    ///
    /// Because admin users are cross election event entities, a
    /// dummy election event id will be used instead, with value
    /// electoral_log::messages::Message:GENERIC_EVENT.
    ///
    /// FIXME: it may be necessary to implement a tenant-wide electoral
    /// log to save this type of message. An admin user could be created
    /// in the context of one event and the notification will only
    /// be present in its log, even if the corresponding signing private key
    /// would be used in other events.
    pub async fn post_admin_pk(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        user_id: &str,
        username: Option<String>,
        pk_der_b64: &str,
        elections_ids: Option<String>,
        user_area_id: Option<String>,
    ) -> Result<()> {
        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            None,
            elog_database,
        )
        .await?;
        let system_sk = protocol_manager.get_signing_key().clone();
        let sd = SigningData::new(system_sk.clone(), "", system_sk.clone());

        let message = Message::admin_public_key_message(
            TenantIdString(tenant_id.to_string()),
            Some(user_id.to_string()),
            username,
            PublicKeyDerB64(pk_der_b64.to_string()),
            &sd,
            elections_ids,
            user_area_id,
        )?;

        let elog = ElectoralLog {
            sd,
            elog_database: elog_database.to_string(),
        };

        let ret = elog.post(&message).await;

        if ret.is_err() {
            tracing::error!(
                "Unable to post public key for admin user {:?}, {:?}",
                message,
                ret
            );
        }

        ret
    }

    #[instrument(skip(self, pseudonym_h, vote_h))]
    pub async fn post_cast_vote(
        &self,
        tenant_id: String,
        event_id: String,
        election_id: Option<String>,
        pseudonym_h: PseudonymHash,
        vote_h: CastVoteHash,
        voter_ip: String,
        voter_country: String,
        voter_id: String,
        voter_username: Option<String>,
        area_id: String,
    ) -> Result<()> {
        let event = EventIdString(event_id.clone());
        let election = ElectionIdString(election_id);
        let ip = VoterIpString(voter_ip);
        let country = VoterCountryString(voter_country);

        let message = Message::cast_vote_message(
            event,
            election,
            pseudonym_h,
            vote_h,
            &self.sd,
            ip,
            country,
            Some(voter_id.clone()),
            voter_username.clone(),
            area_id,
        )?;
        let board_message: ElectoralLogMessage = (&message).try_into().with_context(|| {
            "Error converting Message::cast_vote_message into ElectoralLogMessage"
        })?;
        let input = LogEventInput {
            election_event_id: event_id,
            message_type: LogMessageType::Internal,
            attempts: 0,
            retry_at: None,
            user_id: Some(voter_id),
            username: voter_username,
            tenant_id,
            body: LogEventBody::Plain(
                serde_json::to_string(&board_message)
                    .with_context(|| "Error serializing ElectoralLogMessage")?,
            ),
        };
        let celery_app = get_celery_app().await;
        celery_app
            .send_task(enqueue_electoral_log_event::new(input))
            .await?;
        Ok(())
    }

    #[instrument(skip(self, pseudonym_h))]
    pub async fn post_cast_vote_error(
        &self,
        tenant_id: String,
        event_id: String,
        election_id: Option<String>,
        pseudonym_h: PseudonymHash,
        error: String,
        voter_ip: String,
        voter_country: String,
        voter_id: String,
        voter_username: Option<String>,
        area_id: String,
    ) -> Result<()> {
        let event = EventIdString(event_id.clone());
        let election = ElectionIdString(election_id);
        let error = CastVoteErrorString(error);
        let ip = VoterIpString(voter_ip);
        let country = VoterCountryString(voter_country);

        let message = Message::cast_vote_error_message(
            event,
            election,
            pseudonym_h,
            error,
            &self.sd,
            ip,
            country,
            Some(voter_id.clone()),
            area_id,
        )?;
        let board_message: ElectoralLogMessage = (&message).try_into().with_context(|| {
            "Error converting Message::cast_vote_error_message into ElectoralLogMessage"
        })?;
        let input = LogEventInput {
            election_event_id: event_id,
            message_type: LogMessageType::Internal,
            attempts: 0,
            retry_at: None,
            user_id: Some(voter_id),
            username: voter_username.clone(),
            tenant_id,
            body: LogEventBody::Plain(
                serde_json::to_string(&board_message)
                    .with_context(|| "Error serializing post cast vote")?,
            ),
        };
        let celery_app = get_celery_app().await;
        celery_app
            .send_task(enqueue_electoral_log_event::new(input))
            .await?;
        Ok(())
    }

    #[instrument(skip(self))]
    pub async fn post_election_published(
        &self,
        event_id: String,
        election_id: Option<String>,
        ballot_pub_id: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = ElectionIdString(election_id.clone());
        let ballot_pub_id = BallotPublicationIdString(ballot_pub_id);

        let message = Message::election_published_message(
            event,
            election,
            ballot_pub_id,
            &self.sd,
            user_id,
            username,
        )?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_election_open(
        &self,
        event_id: String,
        election_id: Option<String>,
        elections_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));
        let message = Message::election_open_message(
            event,
            election,
            elections_ids,
            voting_channel,
            &self.sd,
            user_id,
            username,
        )?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_election_pause(
        &self,
        event_id: String,
        election_id: Option<String>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));

        let message = Message::election_pause_message(
            event,
            election,
            voting_channel,
            &self.sd,
            user_id,
            username,
        )?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_election_close(
        &self,
        event_id: String,
        election_id: Option<String>,
        elections_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));

        let message = Message::election_close_message(
            event,
            election,
            elections_ids,
            voting_channel,
            &self.sd,
            user_id,
            username,
        )?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_keycloak_event(
        &self,
        event_id: String,
        event_type: String,
        error_message: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let error_message = ErrorMessageString(error_message);
        let event_type = KeycloakEventTypeString(event_type);
        let message = Message::keycloak_user_event(
            event,
            event_type,
            error_message,
            user_id,
            username,
            &self.sd,
            None,
        )?;
        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_keygen(
        &self,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);

        let message = Message::keygen_message(event, &self.sd, user_id, username, election_id)?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_key_insertion_start(
        &self,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        elections_ids: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);

        let message =
            Message::key_insertion_start(event, &self.sd, user_id, username, elections_ids)?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_key_insertion(
        &self,
        event_id: String,
        trustee_name: String,
        user_id: Option<String>,
        username: Option<String>,
        elections_ids: String,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let trustee_name = TrusteeNameString(trustee_name);

        let message = Message::key_insertion_message(
            event,
            trustee_name,
            &self.sd,
            user_id,
            username,
            Some(elections_ids),
        )?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_tally_open(
        &self,
        event_id: String,
        election_id: Option<String>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = ElectionIdString(election_id);

        let message = Message::tally_open_message(event, election, &self.sd, user_id, username)?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub(crate) async fn post_tally_close(
        &self,
        event_id: String,
        election_id: Option<String>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = ElectionIdString(election_id);

        let message = Message::tally_close_message(event, election, &self.sd, user_id, username)?;

        self.post(&message).await
    }

    #[instrument(skip(self))]
    pub async fn post_send_template(
        &self,
        message: Option<String>,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = ElectionIdString(election_id);

        let message = Message::send_template(
            event, election, &self.sd, user_id, username, message, area_id,
        )
        .map_err(|e| anyhow!("Error sending template: {e:?}"))?;

        self.post(&message).await
    }

    async fn post(&self, message: &Message) -> Result<()> {
        let board_message: ElectoralLogMessage = message.try_into()?;
        let ms = vec![board_message];

        retry_with_exponential_backoff(
            // The closure we want to call repeatedly
            || async {
                let mut client = get_board_client().await?;
                client
                    .insert_electoral_log_messages(self.elog_database.as_str(), &ms)
                    .await
            },
            // Maximum number of retries:
            5,
            // Initial backoff:
            Duration::from_millis(100),
        )
        .await
    }

    /// Builds a keycloak event message and returns the resulting ElectoralLogMessage.
    pub fn build_keycloak_event_message(
        &self,
        event_id: String,
        event_type: String,
        error_message: String,
        user_id: Option<String>,
        username: Option<String>,
        area_id: Option<String>,
    ) -> Result<ElectoralLogMessage> {
        let event = EventIdString(event_id);
        let error_message = ErrorMessageString(error_message);
        let event_type = KeycloakEventTypeString(event_type);
        let message = &Message::keycloak_user_event(
            event,
            event_type,
            error_message,
            user_id,
            username,
            &self.sd,
            area_id,
        )?;
        let board_message: ElectoralLogMessage = message.try_into()?;
        Ok(board_message)
    }

    /// Builds a send-template message and returns the resulting ElectoralLogMessage.
    pub fn build_send_template_message(
        &self,
        message_body: Option<String>,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
    ) -> Result<ElectoralLogMessage> {
        let event = EventIdString(event_id);
        let election = ElectionIdString(election_id);
        let message = &Message::send_template(
            event,
            election,
            &self.sd,
            user_id,
            username,
            message_body,
            area_id,
        )
        .map_err(|e| anyhow!("Error creating send template message: {:?}", e))?;
        let board_message: ElectoralLogMessage = message.try_into()?;
        Ok(board_message)
    }

    #[instrument(skip(self))]
    pub async fn import_from_csv(&self, logs_file: &NamedTempFile) -> Result<()> {
        let batch_size: usize = PgConfig::from_env()?.default_sql_batch_size.try_into()?;
        let mut rdr = csv::Reader::from_reader(logs_file);

        let mut client = get_board_client().await?;
        client.open_session(self.elog_database.as_str()).await?;
        let tx = client.new_tx(TxMode::ReadWrite).await?;

        // Allocate a vector with capacity equal to the batch size.
        let mut messages: Vec<ElectoralLogMessage> = Vec::with_capacity(batch_size);

        for result in rdr.deserialize() {
            let row: ElectoralLogRow =
                result.map_err(|err| anyhow::Error::new(err).context("Failed to read CSV row"))?;
            let message: &Message =
                &Message::strand_deserialize(&general_purpose::STANDARD_NO_PAD.decode(&row.data)?)
                    .map_err(|err| anyhow!("Failed to deserialize message: {:?}", err))?;
            let electoral_log_message: ElectoralLogMessage = message.try_into()?;
            messages.push(electoral_log_message);

            // Once we reach the batch size, flush the batch.
            if messages.len() >= batch_size {
                client
                    .insert_electoral_log_messages_batch(&tx, &messages)
                    .await?;
                messages.clear();
            }
        }

        // Flush any remaining messages that didn't complete a full batch.
        if !messages.is_empty() {
            client
                .insert_electoral_log_messages_batch(&tx, &messages)
                .await?;
        }

        client.commit(&tx).await?;
        client.close_session().await?;
        Ok(())
    }
}

// Enumeration for the valid fields in the immudb table
#[derive(Debug, Deserialize, Hash, PartialEq, Eq, EnumString, Display)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum OrderField {
    Id,
    Created,
    StatementTimestamp,
    StatementKind,
    Message,
    UserId,
    Username,
    SenderPk,
    LogType,
    EventType,
    Description,
    Version,
}

#[derive(Deserialize, Debug)]
pub struct GetElectoralLogBody {
    pub tenant_id: String,
    pub election_event_id: String,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub filter: Option<HashMap<OrderField, String>>,
    pub order_by: Option<HashMap<OrderField, OrderDirection>>,
    pub election_id: Option<String>,
    pub area_ids: Option<Vec<String>>,
    pub only_with_user: Option<bool>,
}

impl GetElectoralLogBody {
    fn page_limit(&self, pg_config: &PgConfig) -> Result<usize> {
        pg_config.page_limit(self.limit.unwrap_or(pg_config.default_sql_limit.into()))
    }

    // Returns the SQL clauses related to the request along with the parameters
    #[instrument(skip_all)]
    fn as_sql(&self, to_count: bool) -> Result<(String, Vec<NamedParam>)> {
        let mut clauses = Vec::new();
        let mut params = Vec::new();

        // Handle filters
        if let Some(filters_map) = &self.filter {
            let mut where_clauses = Vec::new();

            for (field, value) in filters_map {
                info!("Filtering by {field}");
                let param_name = format!("param_{field}");
                match field {
                    OrderField::Id => { // sql INTEGER type
                        let int_value: i64 = value.parse()?;
                        where_clauses.push(format!("id = @{}", param_name));
                        params.push(create_named_param(param_name, Value::N(int_value)));
                    }
                    OrderField::SenderPk | OrderField::UserId | OrderField::Username | OrderField::StatementKind | OrderField::Version => { // sql VARCHAR type
                        where_clauses.push(format!("{field} LIKE @{}", param_name));
                        params.push(create_named_param(param_name, Value::S(value.to_string())));
                    }
                    OrderField::StatementTimestamp | OrderField::Created => { // sql TIMESTAMP type
                        // these have their own column and are inside of Message´s column as well
                        let datetime = ISO8601::to_date_utc(&value)
                            .map_err(|err| anyhow!("Failed to parse timestamp: {:?}", err))?;
                        let ts: i64 = datetime.timestamp();
                        let ts_end: i64 = ts + 60; // Search along that minute, the second is not specified by the front.
                        let param_name_end = format!("{param_name}_end");
                        where_clauses.push(format!("{field} >= @{} AND {field} < @{}", param_name, param_name_end));
                        params.push(create_named_param(param_name, Value::Ts(ts)));
                        params.push(create_named_param(param_name_end, Value::Ts(ts_end)));
                    }
                    OrderField::EventType | OrderField::LogType | OrderField::Description // these have no column but are inside of Message
                    | OrderField::Message => {} // Message column is sql BLOB type and it´s encrypted so we can't search it without expensive operations
                }
            }

            if !where_clauses.is_empty() {
                clauses.push(format!("WHERE {}", where_clauses.join(" AND ")));
            }
        };

        // Build a single extra clause.
        // This clause returns rows if:
        // - @election_filter is non-empty and matches election_id, OR
        // - @area_filter is non-empty and matches area_id, OR
        // - Both election_id and area_id are either '' or NULL. (General to all elections log)
        let mut extra_where_clauses = Vec::new();
        if self.election_id.is_some() || self.area_ids.is_some() {
            let mut conds = Vec::new();

            if let Some(election) = &self.election_id {
                if !election.is_empty() {
                    params.push(create_named_param(
                        "param_election".to_string(),
                        Value::S(election.clone()),
                    ));
                    conds.push("election_id LIKE @param_election".to_string());
                }
            }

            if let Some(area_ids) = &self.area_ids {
                if !area_ids.is_empty() {
                    let placeholders: Vec<String> = area_ids
                        .iter()
                        .enumerate()
                        .map(|(i, _)| format!("@param_area{}", i))
                        .collect();
                    for (i, area) in area_ids.into_iter().enumerate() {
                        let param_name = format!("param_area{}", i);
                        params.push(create_named_param(
                            param_name.clone(),
                            Value::S(area.clone()),
                        ));
                    }
                    conds.push(format!(
                        "(@param_area0 <> '' AND area_id IN ({}))",
                        placeholders.join(", ")
                    ));
                }
            }

            // if neither filter matches, return logs where both fields are empty or NULL.
            conds.push(
                "((election_id = '' OR election_id IS NULL) AND (area_id = '' OR area_id IS NULL))"
                    .to_string(),
            );

            extra_where_clauses.push(format!("({})", conds.join(" OR ")));
        }

        // Handle only_with_user
        if self.only_with_user.unwrap_or(false) {
            extra_where_clauses.push("(user_id IS NOT NULL AND user_id <> '')".to_string());
        }

        if !extra_where_clauses.is_empty() {
            match clauses.len() {
                0 => {
                    clauses.push(format!("WHERE {}", extra_where_clauses.join(" AND ")));
                }
                _ => {
                    let where_clause = clauses.pop().ok_or(anyhow!("Empty clause"))?;
                    clauses.push(format!(
                        "{} AND {}",
                        where_clause,
                        extra_where_clauses.join(" AND ")
                    ));
                }
            }
        }

        // Handle order_by
        if !to_count && self.order_by.is_some() {
            let order_by_clauses: Vec<String> = self
                .order_by
                .as_ref()
                .ok_or(anyhow!("Empty order clause"))?
                .iter()
                .map(|(field, direction)| format!("{field} {direction}"))
                .collect();
            if order_by_clauses.len() > 0 {
                clauses.push(format!("ORDER BY {}", order_by_clauses.join(", ")));
            }
        }

        // Handle limit
        if !to_count {
            let limit_param_name = String::from("limit");
            let limit = i64::try_from(self.page_limit(&PgConfig::from_env()?)?)?;
            clauses.push(format!("LIMIT @{limit_param_name}"));
            params.push(create_named_param(limit_param_name, Value::N(limit)));
        }

        // Handle offset
        if !to_count && self.offset.is_some() {
            let offset_param_name = String::from("offset");
            let offset = std::cmp::max(self.offset.unwrap_or(0), 0);
            clauses.push(format!("OFFSET @{}", offset_param_name));
            params.push(create_named_param(offset_param_name, Value::N(offset)));
        }

        Ok((clauses.join(" "), params))
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ElectoralLogRow {
    pub id: i64,
    pub created: i64,
    pub statement_timestamp: i64,
    pub statement_kind: String,
    pub message: String,
    pub data: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
}
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct StatementHeadDataString {
    pub event: String,
    pub kind: String,
    pub timestamp: i64,
    pub event_type: String,
    pub log_type: String,
    pub description: String,
}

impl ElectoralLogRow {
    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn created(&self) -> i64 {
        self.created
    }

    pub fn statement_timestamp(&self) -> i64 {
        self.statement_timestamp
    }

    pub fn statement_kind(&self) -> &str {
        &self.statement_kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn user_id(&self) -> Option<&str> {
        self.user_id.as_ref().map(|s| s.as_str())
    }

    pub fn username(&self) -> Option<&str> {
        self.username.as_ref().map(|s| s.as_str())
    }

    pub fn statement_head_data(&self) -> Result<StatementHeadDataString> {
        let message: serde_json::Value = deserialize_str(&self.message).map_err(|err| {
            anyhow!(format!(
                "{:?}, Failed to parse message: {}",
                err, self.message
            ))
        })?;

        let Some(statement) = message.get("statement") else {
            return Err(anyhow!(
                "Failed to get statement from message: {}",
                self.message
            ));
        };

        let Some(head) = statement.get("head") else {
            return Err(anyhow!(
                "Failed to get head from statement: {}",
                self.message
            ));
        };

        let data: StatementHeadDataString = deserialize_value(head.clone())
            .map_err(|err| anyhow!(format!("{:?}, Failed to parse head: {}", err, head)))?;

        Ok(data)
    }
}

impl TryFrom<ElectoralLogMessage> for ElectoralLogRow {
    type Error = anyhow::Error;

    fn try_from(elog_msg: ElectoralLogMessage) -> Result<Self, Self::Error> {
        let serialized = general_purpose::STANDARD_NO_PAD.encode(elog_msg.message.clone());
        let deserialized_message = Message::strand_deserialize(&elog_msg.message)
            .map_err(|e| anyhow!("Error deserializing message: {e:?}"))?;

        Ok(ElectoralLogRow {
            id: elog_msg.id,
            created: elog_msg.created,
            statement_timestamp: elog_msg.statement_timestamp,
            statement_kind: elog_msg.statement_kind.clone(),
            message: serde_json::to_string_pretty(&deserialized_message)
                .with_context(|| "Error serializing message to json")?,
            data: serialized,
            user_id: elog_msg.user_id.clone(),
            username: elog_msg.username.clone(),
        })
    }
}

impl TryFrom<&Row> for ElectoralLogRow {
    type Error = anyhow::Error;

    fn try_from(row: &Row) -> Result<Self, Self::Error> {
        let mut id = 0;
        let mut created: i64 = 0;
        let mut sender_pk = String::from("");
        let mut statement_timestamp: i64 = 0;
        let mut statement_kind = String::from("");
        let mut message = vec![];
        let mut user_id = None;
        let mut username = None;

        for (column, value) in row.columns.iter().zip(row.values.iter()) {
            match column.as_str() {
                c if c.ends_with(".id)") => {
                    assign_value!(Value::N, value, id)
                }
                c if c.ends_with(".created)") => {
                    assign_value!(Value::Ts, value, created)
                }
                c if c.ends_with(".sender_pk)") => {
                    assign_value!(Value::S, value, sender_pk)
                }
                c if c.ends_with(".statement_timestamp)") => {
                    assign_value!(Value::Ts, value, statement_timestamp)
                }
                c if c.ends_with(".statement_kind)") => {
                    assign_value!(Value::S, value, statement_kind)
                }
                c if c.ends_with(".message)") => {
                    assign_value!(Value::Bs, value, message)
                }
                c if c.ends_with(".user_id)") => match value.value.as_ref() {
                    Some(Value::S(inner)) => user_id = Some(inner.clone()),
                    Some(Value::Null(_)) => user_id = None,
                    None => user_id = None,
                    _ => return Err(anyhow!("invalid column value for 'user_id'")),
                },
                c if c.ends_with(".username)") => match value.value.as_ref() {
                    Some(Value::S(inner)) => username = Some(inner.clone()),
                    Some(Value::Null(_)) => username = None,
                    None => username = None,
                    _ => return Err(anyhow!("invalid column value for 'username'")),
                },
                _ => return Err(anyhow!("invalid column found '{}'", column.as_str())),
            }
        }
        let deserialized_message =
            Message::strand_deserialize(&message).with_context(|| "Error deserializing message")?;
        let serialized = general_purpose::STANDARD_NO_PAD.encode(message);
        Ok(ElectoralLogRow {
            id,
            created,
            statement_timestamp,
            statement_kind,
            message: serde_json::to_string_pretty(&deserialized_message)
                .with_context(|| "Error serializing message to json")?,
            data: serialized,
            user_id,
            username,
        })
    }
}

pub const IMMUDB_ROWS_LIMIT: usize = 25_000;

#[instrument(err)]
pub async fn list_electoral_log(input: GetElectoralLogBody) -> Result<DataList<ElectoralLogRow>> {
    let mut client: Client = get_immudb_client().await?;
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(
        input.tenant_id.as_str(),
        input.election_event_id.as_str(),
        &slug,
    );

    event!(Level::INFO, "database name = {board_name}");
    client.open_session(&board_name).await?;
    let (clauses, params) = input.as_sql(false)?;
    let (clauses_to_count, count_params) = input.as_sql(true)?;
    info!("clauses ?:= {clauses}");
    let sql = format!(
        r#"
        SELECT
            id,
            created,
            sender_pk,
            statement_timestamp,
            statement_kind,
            message,
            user_id,
            username
        FROM electoral_log_messages
        {clauses}
        "#,
    );
    info!("query: {sql}");
    let sql_query_response = client.streaming_sql_query(&sql, params).await?;

    let limit = input.page_limit(&PgConfig::from_env()?)?;
    info!("list_electoral_log: limit = {}", limit);
    let mut rows: Vec<ElectoralLogRow> = Vec::with_capacity(limit);
    let mut resp_stream = sql_query_response.into_inner();
    while let Some(streaming_batch) = resp_stream.next().await {
        let items = streaming_batch?
            .rows
            .iter()
            .map(ElectoralLogRow::try_from)
            .collect::<Result<Vec<ElectoralLogRow>>>()?;
        rows.extend(items);
    }

    let sql = format!(
        r#"
        SELECT
            COUNT(*)
        FROM electoral_log_messages
        {clauses_to_count}
        "#,
    );
    let sql_query_response = client.sql_query(&sql, count_params).await?;
    let mut rows_iter = sql_query_response
        .get_ref()
        .rows
        .iter()
        .map(Aggregate::try_from);

    let aggregate = rows_iter
        // get the first item
        .next()
        // unwrap the Result and Option
        .ok_or(anyhow!("No aggregate found"))??;

    client.close_session().await?;
    Ok(DataList {
        items: rows,
        total: TotalAggregate {
            aggregate: aggregate,
        },
    })
}

#[instrument(err)]
pub async fn count_electoral_log(input: GetElectoralLogBody) -> Result<i64> {
    let mut client = get_immudb_client().await?;
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(
        input.tenant_id.as_str(),
        input.election_event_id.as_str(),
        &slug,
    );

    info!("board name: {board_name}");
    client.open_session(&board_name).await?;

    let (clauses_to_count, count_params) = input.as_sql(true)?;
    let sql = format!(
        r#"
        SELECT COUNT(*)
        FROM electoral_log_messages
        {clauses_to_count}
        "#,
    );

    info!("query: {sql}");

    let sql_query_response = client.sql_query(&sql, count_params).await?;

    let mut rows_iter = sql_query_response
        .get_ref()
        .rows
        .iter()
        .map(Aggregate::try_from);
    let aggregate = rows_iter
        .next()
        .ok_or_else(|| anyhow!("No aggregate found"))??;

    client.close_session().await?;
    Ok(aggregate.count as i64)
}

const VOTER_EDIT_EVENT_TYPE: &str = "VOTER_EDIT: ADMIN_PORTAL";
const VOTER_DELETE_EVENT_TYPE: &str = "VOTER_DELETE: ADMIN_PORTAL";

/// The voter attributes whose previous and new values a voter-edit entry
/// records: those the tally reads when it runs. Any other attribute is
/// recorded by name only, as its value can be personal data and the
/// electoral log cannot be erased.
const VALUE_RECORDED_ATTRIBUTES: [&str; 2] = [AREA_ID_ATTR_NAME, AUTHORIZED_ELECTION_IDS_NAME];

/// A field's value before and after a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValueChange<T> {
    pub previous: T,
    pub new: T,
}

/// What a voter edit changed, as a voter-edit entry records it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct VoterChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<ValueChange<Option<bool>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<ValueChange<Option<String>>>,
    /// The changed attributes of `VALUE_RECORDED_ATTRIBUTES`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, ValueChange<Vec<String>>>,
    /// Every other changed field, by name only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed_fields: Vec<String>,
}

/// The fields a voter edit writes. A field it leaves out keeps its value;
/// attributes are merged into the voter's, as `KeycloakAdminClient::edit_user`
/// does.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoterEdit<'a> {
    pub enabled: Option<bool>,
    pub attributes: Option<&'a HashMap<String, Vec<String>>>,
    pub email: Option<&'a str>,
    pub first_name: Option<&'a str>,
    pub last_name: Option<&'a str>,
    pub username: Option<&'a str>,
}

impl VoterEdit<'_> {
    /// Whether the edit writes any field a voter-edit entry records: a
    /// password-only edit does not.
    pub fn writes_recorded_fields(&self) -> bool {
        self.enabled.is_some()
            || self
                .attributes
                .is_some_and(|attributes| !attributes.is_empty())
            || self.email.is_some()
            || self.first_name.is_some()
            || self.last_name.is_some()
            || self.username.is_some()
    }
}

fn sorted_values(values: Option<&Vec<String>>) -> Vec<String> {
    let mut values: Vec<String> = values.cloned().unwrap_or_default();
    values.sort_unstable();
    values
}

impl VoterChanges {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// What `edit` changes in `current`, the voter as it was before the
    /// edit. A value written again unchanged, or attribute values in another
    /// order, are no change.
    pub fn from_edit(current: &User, edit: &VoterEdit<'_>) -> Self {
        let mut changes = Self::default();
        if let Some(new) = edit.enabled.filter(|new| current.enabled != Some(*new)) {
            changes.enabled = Some(ValueChange {
                previous: current.enabled,
                new: Some(new),
            });
        }
        // Keycloak stores usernames in lower case, as it does e-mail
        // addresses.
        if let Some(new) = edit
            .username
            .map(str::to_lowercase)
            .filter(|new| current.username.as_deref() != Some(new.as_str()))
        {
            changes.username = Some(ValueChange {
                previous: current.username.clone(),
                new: Some(new),
            });
        }
        let current_attributes = current.attributes.clone().unwrap_or_default();
        for (name, values) in edit.attributes.into_iter().flatten() {
            let previous = sorted_values(current_attributes.get(name));
            let new = sorted_values(Some(values));
            if previous == new {
                continue;
            }
            if VALUE_RECORDED_ATTRIBUTES.contains(&name.as_str()) {
                changes
                    .attributes
                    .insert(name.clone(), ValueChange { previous, new });
            } else {
                changes.changed_fields.push(name.clone());
            }
        }
        // Keycloak stores e-mail addresses in lower case.
        if edit.email.is_some_and(|new| {
            !current
                .email
                .as_deref()
                .is_some_and(|email| email.eq_ignore_ascii_case(new))
        }) {
            changes.changed_fields.push("email".to_string());
        }
        if edit
            .first_name
            .is_some_and(|new| current.first_name.as_deref() != Some(new))
        {
            changes.changed_fields.push("first_name".to_string());
        }
        if edit
            .last_name
            .is_some_and(|new| current.last_name.as_deref() != Some(new))
        {
            changes.changed_fields.push("last_name".to_string());
        }
        changes.changed_fields.sort_unstable();
        changes
    }
}

/// A user an entry names: the voter, or the admin who made the change.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ElectoralLogUser<'a> {
    pub user_id: &'a str,
    pub username: Option<&'a str>,
}

#[derive(Serialize)]
struct VoterEditBody<'a> {
    action: &'static str,
    source: &'static str,
    voter: ElectoralLogUser<'a>,
    initiated_by: ElectoralLogUser<'a>,
    changes: &'a VoterChanges,
}

/// The queued event whose entry records an Admin Portal voter edit: the
/// voter, the admin who made it and what it changed. The log worker builds
/// the entry and signs it with the board's system key.
#[instrument(skip_all, err)]
pub fn voter_edit_event(
    tenant_id: &str,
    election_event_id: &str,
    voter: ElectoralLogUser<'_>,
    admin: ElectoralLogUser<'_>,
    changes: &VoterChanges,
) -> Result<LogEventInput> {
    let body = serde_json::to_string(&VoterEditBody {
        action: "voter_edited",
        source: "admin_portal",
        voter,
        initiated_by: admin,
        changes,
    })
    .context("Failed to serialize voter-edit electoral-log details")?;
    Ok(keycloak_event_input(
        tenant_id,
        election_event_id,
        voter,
        VOTER_EDIT_EVENT_TYPE,
        body,
    ))
}

#[derive(Serialize)]
struct VoterDeleteBody<'a> {
    action: &'static str,
    voter: ElectoralLogUser<'a>,
    initiated_by: ElectoralLogUser<'a>,
}

/// The queued event whose entry records that an admin deleted a voter in
/// the Admin Portal.
#[instrument(skip_all, err)]
pub fn voter_delete_event(
    tenant_id: &str,
    election_event_id: &str,
    voter: ElectoralLogUser<'_>,
    admin: ElectoralLogUser<'_>,
) -> Result<LogEventInput> {
    let body = serde_json::to_string(&VoterDeleteBody {
        action: "voter_deleted",
        voter,
        initiated_by: admin,
    })
    .context("Failed to serialize voter-delete electoral-log details")?;
    Ok(keycloak_event_input(
        tenant_id,
        election_event_id,
        voter,
        VOTER_DELETE_EVENT_TYPE,
        body,
    ))
}

fn keycloak_event_input(
    tenant_id: &str,
    election_event_id: &str,
    voter: ElectoralLogUser<'_>,
    event_type: &str,
    body: String,
) -> LogEventInput {
    LogEventInput {
        election_event_id: election_event_id.to_string(),
        message_type: LogMessageType::KeycloakEvent(event_type.to_string()),
        user_id: Some(voter.user_id.to_string()),
        username: voter.username.map(str::to_string),
        tenant_id: tenant_id.to_string(),
        body: LogEventBody::Plain(body),
        attempts: 0,
        retry_at: None,
    }
}

/// Sends `event` to the durable electoral-log queue, which the batch
/// dispatcher stores in the event's log.
#[instrument(skip_all, err)]
pub async fn enqueue_log_event(event: LogEventInput) -> Result<()> {
    get_celery_app()
        .await
        .send_task(enqueue_electoral_log_event::new(event))
        .await
        .context("Failed to queue the electoral-log event")?;
    Ok(())
}

#[cfg(test)]
mod page_limit_tests {
    use super::*;

    fn body_with_limit(limit: Option<i64>) -> GetElectoralLogBody {
        GetElectoralLogBody {
            tenant_id: String::new(),
            election_event_id: String::new(),
            limit,
            offset: None,
            filter: None,
            order_by: None,
            election_id: None,
            area_ids: None,
            only_with_user: None,
        }
    }

    #[test]
    fn page_limit_is_capped_by_low_sql_limit() {
        let pg_config = PgConfig::default();
        let low_sql_limit = usize::try_from(pg_config.low_sql_limit).unwrap();
        for limit in [i64::from(i32::MAX), i64::MAX / 1024] {
            assert_eq!(
                body_with_limit(Some(limit)).page_limit(&pg_config).unwrap(),
                low_sql_limit
            );
        }
    }

    #[test]
    fn page_limit_keeps_a_smaller_request() {
        let page_limit = body_with_limit(Some(25)).page_limit(&PgConfig::default());
        assert_eq!(page_limit.unwrap(), 25);
    }

    #[test]
    fn page_limit_defaults_to_default_sql_limit() {
        let pg_config = PgConfig::default();
        assert_eq!(
            body_with_limit(None).page_limit(&pg_config).unwrap(),
            usize::try_from(pg_config.default_sql_limit).unwrap()
        );
    }

    #[test]
    fn page_limit_rejects_a_non_positive_low_sql_limit() {
        for low_sql_limit in [0, -1] {
            let pg_config = PgConfig {
                low_sql_limit,
                ..PgConfig::default()
            };
            assert!(body_with_limit(Some(25)).page_limit(&pg_config).is_err());
        }
    }

    #[test]
    fn page_limit_rejects_zero_and_negative_values() {
        for limit in [0, -1, i64::MIN] {
            assert!(body_with_limit(Some(limit))
                .page_limit(&PgConfig::default())
                .is_err());
        }
    }
}

#[cfg(test)]
mod voter_change_log_tests {
    use super::*;
    use electoral_log::messages::statement::StatementBody;
    use serde_json::json;
    use strand::signature::StrandSignaturePk;

    const ADMIN: ElectoralLogUser<'static> = ElectoralLogUser {
        user_id: "admin-id",
        username: Some("admin"),
    };

    fn attributes(values: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
        values
            .iter()
            .map(|(name, values)| {
                (
                    name.to_string(),
                    values.iter().map(|value| value.to_string()).collect(),
                )
            })
            .collect()
    }

    fn voter() -> User {
        User {
            id: Some("voter-id".to_string()),
            username: Some("voter".to_string()),
            email: Some("voter@example.com".to_string()),
            first_name: Some("Ada".to_string()),
            last_name: Some("Lovelace".to_string()),
            enabled: Some(true),
            attributes: Some(attributes(&[
                (AREA_ID_ATTR_NAME, &["area-a"]),
                (AUTHORIZED_ELECTION_IDS_NAME, &["mayor", "council"]),
                ("date-of-birth", &["1990-01-01"]),
            ])),
            ..User::default()
        }
    }

    /// The entry the batch worker builds from a queued event, as JSON.
    fn signed_entry_details(queued: &LogEventInput) -> (String, serde_json::Value) {
        let input: LogEventInput =
            serde_json::from_value(serde_json::to_value(queued).unwrap()).unwrap();
        let LogMessageType::KeycloakEvent(event_type) = &input.message_type else {
            panic!("not a Keycloak event: {:?}", input.message_type);
        };
        let system_sk = StrandSignatureSk::r#gen().unwrap();
        let log = ElectoralLog {
            sd: SigningData::new(system_sk.clone(), "", system_sk.clone()),
            elog_database: "board".to_string(),
        };
        let entry = log
            .build_keycloak_event_message(
                input.election_event_id.clone(),
                event_type.clone(),
                input.body.as_raw(),
                input.user_id.clone(),
                input.username.clone(),
                None,
            )
            .unwrap();
        assert_eq!(entry.user_id.as_deref(), Some("voter-id"));
        let message = Message::strand_deserialize(&entry.message).unwrap();
        message
            .verify(&StrandSignaturePk::from_sk(&system_sk).unwrap())
            .unwrap();
        let StatementBody::KeycloakUserEvent(details, event_type) = &message.statement.body else {
            panic!("not a Keycloak user event: {:?}", message.statement.body);
        };
        (
            event_type.0.clone(),
            serde_json::from_str(&details.0).unwrap(),
        )
    }

    #[test]
    fn an_edit_records_tally_fields_by_value_and_other_fields_by_name() {
        let edit_attributes = attributes(&[
            (AREA_ID_ATTR_NAME, &["area-b"]),
            (AUTHORIZED_ELECTION_IDS_NAME, &["mayor"]),
            ("date-of-birth", &["1991-01-01"]),
        ]);
        let edit = VoterEdit {
            enabled: Some(false),
            attributes: Some(&edit_attributes),
            email: Some("new@example.com"),
            first_name: Some("Ada"),
            last_name: Some("Byron"),
            username: Some("Voter-2"),
        };
        let changes = VoterChanges::from_edit(&voter(), &edit);

        let queued = voter_edit_event(
            "tenant-id",
            "event-id",
            ElectoralLogUser {
                user_id: "voter-id",
                username: Some("voter-2"),
            },
            ADMIN,
            &changes,
        )
        .unwrap();
        let (event_type, details) = signed_entry_details(&queued);

        assert_eq!(event_type, "VOTER_EDIT: ADMIN_PORTAL");
        assert_eq!(
            details,
            json!({
                "action": "voter_edited",
                "source": "admin_portal",
                "voter": {"user_id": "voter-id", "username": "voter-2"},
                "initiated_by": {"user_id": "admin-id", "username": "admin"},
                "changes": {
                    "enabled": {"previous": true, "new": false},
                    "username": {"previous": "voter", "new": "voter-2"},
                    "attributes": {
                        "area-id": {"previous": ["area-a"], "new": ["area-b"]},
                        "authorized-election-ids": {
                            "previous": ["council", "mayor"],
                            "new": ["mayor"],
                        },
                    },
                    "changed_fields": ["date-of-birth", "email", "last_name"],
                },
            })
        );
    }

    #[test]
    fn values_written_again_unchanged_are_no_change() {
        let edit_attributes = attributes(&[
            (AREA_ID_ATTR_NAME, &["area-a"]),
            (AUTHORIZED_ELECTION_IDS_NAME, &["council", "mayor"]),
            ("first-language", &[]),
        ]);
        let edit = VoterEdit {
            enabled: Some(true),
            attributes: Some(&edit_attributes),
            email: Some("Voter@Example.com"),
            first_name: Some("Ada"),
            last_name: None,
            username: Some("Voter"),
        };

        assert!(edit.writes_recorded_fields());
        let changes = VoterChanges::from_edit(&voter(), &edit);
        assert!(changes.is_empty(), "{changes:?}");
    }

    #[test]
    fn a_password_only_edit_writes_no_recorded_field() {
        let no_attributes = HashMap::new();
        let edit = VoterEdit {
            attributes: Some(&no_attributes),
            ..VoterEdit::default()
        };

        assert!(!edit.writes_recorded_fields());
        assert!(VoterChanges::from_edit(&voter(), &edit).is_empty());
    }

    #[test]
    fn a_delete_names_the_voter_and_the_admin() {
        let queued = voter_delete_event(
            "tenant-id",
            "event-id",
            ElectoralLogUser {
                user_id: "voter-id",
                username: None,
            },
            ADMIN,
        )
        .unwrap();
        let (event_type, details) = signed_entry_details(&queued);

        assert_eq!(event_type, "VOTER_DELETE: ADMIN_PORTAL");
        assert_eq!(
            details,
            json!({
                "action": "voter_deleted",
                "voter": {"user_id": "voter-id", "username": null},
                "initiated_by": {"user_id": "admin-id", "username": "admin"},
            })
        );
    }
}
