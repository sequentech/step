// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use std::fs::{self, File};
use std::future::Future;
use std::io::{Read, Write};
use std::str::FromStr;
use std::time::Instant;

use anyhow::{anyhow, Result};
use bb8_postgres::bb8::Pool;
use bb8_postgres::PostgresConnectionManager;
use tokio_postgres::{config::Config, NoTls};
use tonic::{Request, Response, Status};
use tracing::{error, info, warn};

use crate::grpc::{
    BoardMessages, GetBoardsReply, GetBoardsRequest, GetMessagesMultiReply,
    GetMessagesMultiRequest, GetMessagesReply, GetMessagesRequest, GrpcB3Message,
    PutMessagesMultiReply, PutMessagesMultiRequest, MESSAGE_CHUNK_SIZE,
};
use crate::grpc::{PutMessagesReply, PutMessagesRequest};
use crate::messages::statement::StatementType;

use super::validate_board_name;
use crate::client::pgsql::B3MessageRow;
use crate::client::pgsql::PgsqlDbConnectionParams;
use crate::client::pgsql::PooledPgsqlB3Client;
use crate::messages::message::Message;
use crate::messages::trusted_board;
use strand::backend::ristretto::RistrettoCtx;
use strand::serialization::{StrandDeserialize, StrandSerialize};

const BB8_POOL_SIZE: u32 = 20;

use std::path::{Path, PathBuf};

pub struct PgsqlB3Server {
    pool: Pool<PostgresConnectionManager<NoTls>>,
    blob_root: Option<PathBuf>,
}
impl PgsqlB3Server {
    pub async fn new(
        connection: PgsqlDbConnectionParams,
        blob_root: Option<PathBuf>,
    ) -> Result<PgsqlB3Server> {
        let config = Config::from_str(&connection.connection_string())?;
        let manager = PostgresConnectionManager::new(config, NoTls);
        let pool = Pool::builder()
            .max_size(BB8_POOL_SIZE)
            .build(manager)
            .await?;

        Ok(PgsqlB3Server { pool, blob_root })
    }

    async fn get_messages_(
        &self,
        board: &str,
        last_id: i64,
    ) -> Result<(Vec<GrpcB3Message>, bool), Status> {
        validate_board_name(board)
            .map_err(|e| Status::invalid_argument(format!("Invalid board: {e}")))?;

        let c = self.pool.get().await;
        let Ok(c) = c else {
            error!("Pgsql connection failed: {:?}", c.err());
            return Err(Status::internal(format!("Pgsql connection failed")));
        };
        let c = PooledPgsqlB3Client::new(c);

        let messages = c.get_messages(board, last_id).await;
        let Ok(messages) = messages else {
            error!(
                "Failed to retrieve messages from database: {:?}",
                messages.err()
            );
            return Err(Status::internal(format!(
                "Failed to retrieve messages from database"
            )));
        };

        // Need to indicate to the caller that we ran into a limit
        let mut truncated = false;
        let mut ret = if let Some(blob_root) = &self.blob_root {
            // Retrieve the message bytes from the blob store
            let now = Instant::now();
            let mut ret: Vec<GrpcB3Message> = vec![];
            let mut total_bytes = 0;

            let blob_path = Path::new(&blob_root).join(board);
            if !blob_path.exists() {
                fs::create_dir_all(&blob_path)?;
            }

            // We do a first pass to write any messages bytes that may have been written
            // directly into the database (as opposed to the blob store)
            for m in messages.iter().filter(|m| m.message.len() > 0) {
                let path = blob_file(blob_root, board, m);
                if !path.exists() {
                    let mut file = File::create(&path)?;
                    file.write_all(&m.message)?;
                    info!("Wrote {} bytes to {:?}", m.message.len(), path);
                }
            }

            for m in messages.into_iter() {
                let path = blob_file(blob_root, board, &m);

                assert!(path.exists());
                let mut file = File::open(&path)?;
                let mut buffer = vec![];

                let bytes = file.read_to_end(&mut buffer)?;
                info!("read {} bytes from {:?}", bytes, path);
                if bytes > MESSAGE_CHUNK_SIZE {
                    error!(
                        "get_messages_: artifact size exceeds limit {} > {}",
                        bytes, MESSAGE_CHUNK_SIZE
                    );
                    return Err(Status::internal(format!(
                        "get_messages_: artifact size exceeds limit {} > {}",
                        bytes, MESSAGE_CHUNK_SIZE
                    )));
                }
                if total_bytes + bytes > MESSAGE_CHUNK_SIZE {
                    warn!(
                        "get_messages_: truncating response to respect limit {} > {}",
                        total_bytes, MESSAGE_CHUNK_SIZE
                    );
                    truncated = true;
                    break;
                }
                total_bytes += bytes;

                let next = GrpcB3Message {
                    id: m.id,
                    message: buffer,
                    version: m.version,
                };
                ret.push(next);
            }
            info!("Total reads: {}ms", now.elapsed().as_millis());
            ret
        } else {
            // otherwise the message bytes are in the database
            messages
                .into_iter()
                .map(|m| GrpcB3Message {
                    id: m.id,
                    message: m.message,
                    version: m.version,
                })
                .collect()
        };

        ret.sort_unstable_by_key(|m| m.id);

        Ok((ret, truncated))
    }

    async fn put_messages_(
        &self,
        board: &str,
        messages: &Vec<GrpcB3Message>,
    ) -> Result<(), Status> {
        validate_board_name(board)
            .map_err(|e| Status::invalid_argument(format!("Invalid board: {e}")))?;

        let c = self.pool.get().await;
        let Ok(c) = c else {
            error!("Pgsql connection failed: {:?}", c.err());
            return Err(Status::internal(format!("Pgsql connection failed")));
        };
        let mut c = PooledPgsqlB3Client::new(c);

        // The board configuration is provisioned through the database, not through this endpoint.
        let configurations = c
            .get_with_kind_only(board, StatementType::Configuration)
            .await
            .map_err(|e| {
                error!("Failed to load board configuration: {:?}", e);
                Status::internal("Unable to load board configuration")
            })?;
        let configurations = configurations
            .iter()
            .map(|row| -> Result<Message> {
                let bytes = stored_message_bytes(self.blob_root.as_deref(), board, row)?;
                Ok(Message::strand_deserialize(&bytes)?)
            })
            .collect::<Result<Vec<_>>>()
            .map_err(|e| {
                error!("Failed to read board configuration: {:?}", e);
                Status::failed_precondition("Invalid board configuration")
            })?;
        if configurations.len() != 1 {
            return Err(Status::failed_precondition(
                "Board must have one provisioned configuration",
            ));
        }
        let config = trusted_board::verify_board::<RistrettoCtx>(
            &configurations,
            &configurations[0].sender.pk,
        )
        .map_err(|_| Status::failed_precondition("Invalid board configuration"))?;

        // Verify every message before inserting any of them.
        for incoming in messages {
            let message = Message::strand_deserialize(&incoming.message)
                .map_err(|_| Status::invalid_argument("Invalid board message"))?;
            if message.statement.get_kind() == StatementType::Configuration {
                return Err(Status::permission_denied(
                    "Board configuration is provisioned separately",
                ));
            }
            trusted_board::verify_message(&message, &config).map_err(|e| {
                warn!("Rejected message for board '{}': {}", board, e);
                Status::permission_denied("Message authentication failed")
            })?;
        }

        let mut messages = messages
            .iter()
            .map(|m| B3MessageRow::try_from(m))
            .collect::<Result<Vec<B3MessageRow>>>()
            .map_err(|e| Status::internal(format!("Failed to parse grpc messages: {e}")))?;

        // optionally retrieve the message bytes from the blob store
        if let Some(blob_root) = &self.blob_root {
            let now = Instant::now();

            let blob_path = Path::new(blob_root).join(board);
            if !blob_path.exists() {
                fs::create_dir_all(&blob_path)?;
            }

            for m in messages.iter_mut() {
                let path = blob_file(blob_root, board, m);
                let mut file = File::create(&path)?;
                file.write_all(&m.message)?;
                info!("Wrote {} bytes to {:?}", m.message.len(), path);

                // FIXME this is a hack
                // Allows testing and democode to retrieve this artifact
                // directly from the database.
                // If the blob store is to be used effectively, we need
                // an equivalent of PgsqlB3Client that takes the blob
                // store into account, so that it can retrieve
                // metadata from the database and messages (m.message abovev)
                // bytes from the blob store (Could be a submodule direct
                // with a direct function client that then calls
                // PgsqlB3Client for metadata and a BlobStore struct)
                if m.statement_kind != StatementType::PublicKey.to_string() {
                    m.message = vec![];
                }
            }
            info!("Total writes: {}ms", now.elapsed().as_millis());
        }

        let reply = c.insert_messages(board, &messages).await;
        let Ok(_) = reply else {
            error!("Failed to insert messages in database: {:?}", reply.err());
            return Err(Status::internal(format!(
                "Failed to insert messages in database"
            )));
        };

        Ok(())
    }
}

#[tonic::async_trait]
impl super::proto::b3_server::B3 for PgsqlB3Server {
    async fn get_messages(
        &self,
        request: Request<GetMessagesRequest>,
    ) -> Result<Response<GetMessagesReply>, Status> {
        let r = request.get_ref();

        let (messages, truncated) = self.get_messages_(&r.board, r.last_id).await?;

        info!(
            "get_messages: returning {} messages with id > {} for board '{}'",
            messages.len(),
            r.last_id,
            r.board
        );

        let reply = GetMessagesReply {
            messages,
            truncated,
        };
        Ok(Response::new(reply))
    }

    async fn put_messages(
        &self,
        request: Request<PutMessagesRequest>,
    ) -> Result<Response<PutMessagesReply>, Status> {
        let r = request.get_ref();
        info!(
            "put_messages: inserting {} messages into board '{}'",
            r.messages.len(),
            r.board
        );

        self.put_messages_(&r.board, &r.messages).await?;

        let reply = PutMessagesReply {};
        Ok(Response::new(reply))
    }

    async fn get_boards(
        &self,
        _request: Request<GetBoardsRequest>,
    ) -> Result<Response<GetBoardsReply>, Status> {
        let c = self.pool.get().await;
        let Ok(c) = c else {
            error!("Pgsql connection failed: {:?}", c.err());
            return Err(Status::internal(format!("Pgsql connection failed")));
        };
        let c = PooledPgsqlB3Client::new(c);

        let boards = c.get_boards().await;
        let Ok(boards) = boards else {
            error!(
                "Failed to retrieve boards from database: {:?}",
                boards.err()
            );
            return Err(Status::internal(format!(
                "Failed to retrieve boards from database"
            )));
        };

        let boards: Vec<String> = boards.into_iter().map(|b| b.board_name).collect();
        // info!("get_boards returns {} boards", boards.len());

        let reply = GetBoardsReply { boards };
        Ok(Response::new(reply))
    }

    async fn get_messages_multi(
        &self,
        request: Request<GetMessagesMultiRequest>,
    ) -> Result<Response<GetMessagesMultiReply>, Status> {
        let r: &GetMessagesMultiRequest = request.get_ref();

        let now = Instant::now();

        let mut keyed: Vec<BoardMessages> = vec![];
        let mut total_bytes: usize = 0;
        let mut truncated = false;

        for request in &r.requests {
            let (ms, t): (Vec<GrpcB3Message>, bool) =
                self.get_messages_(&request.board, request.last_id).await?;
            if self.blob_root.is_some() {
                if ms.len() > 0 {
                    let mut send: Vec<GrpcB3Message> = vec![];
                    for m in ms.into_iter() {
                        total_bytes += m.message.len();
                        send.push(m);
                    }
                    let k = BoardMessages {
                        board: request.board.clone(),
                        messages: send,
                    };
                    keyed.push(k);

                    if t {
                        truncated = t;
                        break;
                    }
                }
            } else {
                if ms.len() > 0 {
                    let mut send: Vec<GrpcB3Message> = vec![];
                    for m in ms.into_iter() {
                        let next_bytes: usize = m.message.len();
                        if next_bytes > MESSAGE_CHUNK_SIZE {
                            error!("get_messages_multi: encountered single message exceeding limit {} > {}", next_bytes, MESSAGE_CHUNK_SIZE);
                            return Err(Status::internal(format!("get_messages_multi: encountered single message exceeding limit {} > {}", next_bytes, MESSAGE_CHUNK_SIZE)));
                        }
                        total_bytes += next_bytes;
                        if total_bytes > MESSAGE_CHUNK_SIZE {
                            warn!(
                                "get_messages_multi: truncating response to respect limit {} > {}",
                                total_bytes, MESSAGE_CHUNK_SIZE
                            );
                            total_bytes -= next_bytes;
                            truncated = true;
                            break;
                        }
                        send.push(m);
                    }

                    let k = BoardMessages {
                        board: request.board.clone(),
                        messages: send,
                    };
                    keyed.push(k);

                    if truncated {
                        break;
                    }
                }
            }
        }

        if keyed.len() > 0 {
            info!(
                "get_messages_multi: returning {} keyed messages in {}ms, size = {:.3} MB",
                keyed.len(),
                now.elapsed().as_millis(),
                f64::from(total_bytes as u32) / (1024.0 * 1024.0),
            );
        }

        let reply = GetMessagesMultiReply {
            messages: keyed,
            truncated,
        };
        Ok(Response::new(reply))
    }

    async fn put_messages_multi(
        &self,
        request: Request<PutMessagesMultiRequest>,
    ) -> Result<Response<PutMessagesMultiReply>, Status> {
        let r = request.get_ref();

        put_each_board(&r.requests, |request| async move {
            let bytes: usize = request.messages.iter().map(|m| m.message.len()).sum();
            info!(
                "post_messages_multi: received post for '{}' with {} messages",
                request.board,
                request.messages.len()
            );
            let now = std::time::Instant::now();
            self.put_messages_(&request.board, &request.messages)
                .await?;
            info!(
                "messages posted in {}ms ({:.3} MB)",
                now.elapsed().as_millis(),
                f64::from(bytes as u32) / (1024.0 * 1024.0)
            );
            Ok(())
        })
        .await?;

        let reply = PutMessagesMultiReply {};
        Ok(Response::new(reply))
    }
}

/// Posts each board's messages with `put`, continuing with the remaining
/// boards when one fails.
///
/// Returns an error naming the boards that failed, with the status code of
/// the first failure.
async fn put_each_board<'a, F, Fut>(
    requests: &'a [PutMessagesRequest],
    mut put: F,
) -> Result<(), Status>
where
    F: FnMut(&'a PutMessagesRequest) -> Fut,
    Fut: Future<Output = Result<(), Status>>,
{
    let mut failed: Vec<&str> = vec![];
    let mut code = None;
    for request in requests {
        if let Err(status) = put(request).await {
            error!(
                "put_messages_multi: failed to post messages for board '{}': {}",
                request.board,
                status.message()
            );
            code.get_or_insert(status.code());
            failed.push(&request.board);
        }
    }

    match code {
        None => Ok(()),
        Some(code) => Err(Status::new(
            code,
            format!("Failed to post messages for boards: {}", failed.join(", ")),
        )),
    }
}

impl TryFrom<&GrpcB3Message> for B3MessageRow {
    type Error = anyhow::Error;

    fn try_from(message: &GrpcB3Message) -> Result<Self, Self::Error> {
        if message.version != crate::get_schema_version() {
            return Err(anyhow!(
                "Mismatched schema version: {} != {}",
                message.version,
                crate::get_schema_version()
            ));
        }

        let message = Message::strand_deserialize(&message.message)?;
        let created = crate::timestamp();

        let batch: i32 = message.statement.get_batch_number().try_into()?;
        let mix_number: i32 = message.statement.get_mix_number().try_into()?;

        Ok(B3MessageRow {
            id: 0,
            created,
            statement_timestamp: message.statement.get_timestamp(),
            statement_kind: message.statement.get_kind().to_string(),
            message: message.strand_serialize()?,
            batch,
            mix_number,
            sender_pk: message.sender.pk.to_der_b64_string()?,
            version: crate::get_schema_version(),
        })
    }
}

/// Where the blob store keeps a row's message bytes.
fn blob_file(blob_root: &Path, board: &str, row: &B3MessageRow) -> PathBuf {
    let name = format!(
        "{}-{}-{}-{}",
        row.statement_kind, row.sender_pk, row.batch, row.mix_number
    );
    blob_root.join(board).join(name.replace("/", ":"))
}

/// A stored row's message bytes. With a blob store `put_messages_` empties the
/// row's own copy, so they're in the row's file.
fn stored_message_bytes(
    blob_root: Option<&Path>,
    board: &str,
    row: &B3MessageRow,
) -> std::io::Result<Vec<u8>> {
    match blob_root {
        Some(blob_root) if row.message.is_empty() => fs::read(blob_file(blob_root, board, row)),
        _ => Ok(row.message.clone()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::marker::PhantomData;

    use super::*;
    use crate::client::pgsql::PgsqlB3Client;
    use crate::client::pgsql::PgsqlConnectionParams;
    use crate::{
        client::grpc::B3Client,
        grpc::proto::b3_server::B3,
        messages::{
            artifact::Configuration, newtypes::PROTOCOL_MANAGER_INDEX,
            protocol_manager::ProtocolManager,
        },
    };
    use serial_test::serial;
    use strand::{
        backend::ristretto::RistrettoCtx,
        signature::{StrandSignaturePk, StrandSignatureSk},
    };

    use crate::client::pgsql::{create_database, drop_database};

    const PG_DATABASE: &'static str = "protocoldb";
    const PG_HOST: &'static str = "localhost";
    const PG_USER: &'static str = "postgres";
    const PG_PASSW: &'static str = "postgrespw";
    const PG_PORT: u32 = 49153;
    const TEST_BOARD: &'static str = "testboard";

    fn configuration_row(message: Vec<u8>) -> B3MessageRow {
        B3MessageRow {
            id: 1,
            created: 0,
            sender_pk: "sender/pk".to_string(),
            statement_timestamp: 0,
            statement_kind: StatementType::Configuration.to_string(),
            batch: 0,
            mix_number: 0,
            message,
            version: "1".to_string(),
        }
    }

    #[test]
    fn a_row_emptied_for_the_blob_store_is_read_from_its_file() {
        let blob_root = std::env::temp_dir().join(format!("b3-blobs-{}", std::process::id()));
        let row = configuration_row(vec![]);
        fs::create_dir_all(blob_root.join(TEST_BOARD)).unwrap();
        fs::write(blob_file(&blob_root, TEST_BOARD, &row), [1, 2, 3]).unwrap();

        let bytes = stored_message_bytes(Some(&blob_root), TEST_BOARD, &row);

        fs::remove_dir_all(&blob_root).unwrap();
        assert_eq!(bytes.unwrap(), [1, 2, 3]);
    }

    #[test]
    fn a_row_with_its_bytes_is_read_from_the_row() {
        let row = configuration_row(vec![1, 2, 3]);
        let blob_root = Path::new("/nonexistent");

        for root in [None, Some(blob_root)] {
            assert_eq!(
                stored_message_bytes(root, TEST_BOARD, &row).unwrap(),
                [1, 2, 3]
            );
        }
    }

    async fn set_up() -> PgsqlB3Client {
        let c = PgsqlConnectionParams::new(PG_HOST, PG_PORT, PG_USER, PG_PASSW);
        drop_database(&c, PG_DATABASE).await.unwrap();
        create_database(&c, PG_DATABASE).await.unwrap();

        let mut client = PgsqlB3Client::new(&c.with_database(PG_DATABASE))
            .await
            .unwrap();
        client.create_index_ine().await.unwrap();
        client.create_board_ine(TEST_BOARD).await.unwrap();

        client
    }

    #[tokio::test]
    #[ignore]
    #[serial]
    async fn test_put_get_messages() {
        let mut database = set_up().await;
        let manager = ProtocolManager::<RistrettoCtx>::new(StrandSignatureSk::gen().unwrap());
        let trustees: Vec<_> = (0..3)
            .map(|_| ProtocolManager::<RistrettoCtx>::new(StrandSignatureSk::gen().unwrap()))
            .collect();
        let cfg = Configuration::<RistrettoCtx>::new(
            0,
            StrandSignaturePk::from_sk(&manager.signing_key).unwrap(),
            trustees
                .iter()
                .map(|t| StrandSignaturePk::from_sk(&t.signing_key).unwrap())
                .collect(),
            2,
            PhantomData,
        );
        let bootstrap = Message::bootstrap_msg(&cfg, &manager).unwrap();
        database
            .insert_messages(
                TEST_BOARD,
                &vec![B3MessageRow::try_from(bootstrap).unwrap()],
            )
            .await
            .unwrap();
        let c = PgsqlConnectionParams::new(PG_HOST, PG_PORT, PG_USER, PG_PASSW);
        let b3_impl = PgsqlB3Server::new(c.with_database(PG_DATABASE), None)
            .await
            .unwrap();
        let member = Message::configuration_msg(&cfg, &trustees[0]).unwrap();
        let mut mismatched = member.try_clone().unwrap();
        mismatched.sender.pk = cfg.trustees[1].clone();
        let request =
            B3Client::put_messages_request(TEST_BOARD, &[member.try_clone().unwrap(), mismatched])
                .unwrap();
        assert_eq!(
            b3_impl
                .put_messages(tonic::Request::new(request))
                .await
                .unwrap_err()
                .code(),
            tonic::Code::PermissionDenied
        );
        assert_eq!(
            database.get_messages(TEST_BOARD, -1).await.unwrap().len(),
            1,
            "invalid batch must not partially insert"
        );
        let request = B3Client::put_messages_request(
            TEST_BOARD,
            &[Message::bootstrap_msg(&cfg, &manager).unwrap()],
        )
        .unwrap();
        assert_eq!(
            b3_impl
                .put_messages(tonic::Request::new(request))
                .await
                .unwrap_err()
                .code(),
            tonic::Code::PermissionDenied
        );
        let request = B3Client::put_messages_request(TEST_BOARD, &[member]).unwrap();
        b3_impl
            .put_messages(tonic::Request::new(request))
            .await
            .unwrap();

        let request = B3Client::get_messages_request(TEST_BOARD, -1);
        let messages_returned = b3_impl
            .get_messages(tonic::Request::new(request))
            .await
            .unwrap();
        let messages_returned = messages_returned.get_ref();

        assert_eq!(messages_returned.messages.len(), 2);

        let cfg_msg = Message::strand_deserialize(&messages_returned.messages[0].message).unwrap();
        let bytes = cfg_msg.artifact.clone().unwrap();
        let cfg_artifact = Configuration::<RistrettoCtx>::strand_deserialize(&bytes).unwrap();

        let verified = cfg_msg.verify(&cfg_artifact).unwrap();
        assert_eq!(verified.signer_position, PROTOCOL_MANAGER_INDEX);
    }

    #[tokio::test]
    #[ignore]
    #[serial]
    async fn test_get_boards() {
        let _ = set_up().await;

        let c = PgsqlConnectionParams::new(PG_HOST, PG_PORT, PG_USER, PG_PASSW);
        let c = c.with_database(PG_DATABASE);
        let b3_impl = PgsqlB3Server::new(c, None).await.unwrap();

        let request = B3Client::get_boards_request();
        let boards = b3_impl.get_boards(request).await.unwrap();
        let boards = boards.get_ref();

        assert_eq!(boards.boards.len(), 1);
        assert_eq!(boards.boards[0], TEST_BOARD);
    }

    fn put_request(board: &str) -> PutMessagesRequest {
        PutMessagesRequest {
            board: board.to_string(),
            messages: vec![],
        }
    }

    /// A board whose messages cannot be stored does not stop the boards after
    /// it from being stored, and the error names the failed board.
    #[tokio::test]
    async fn put_each_board_continues_after_failed_board() {
        let requests = vec![
            put_request("board_a"),
            put_request("board_b"),
            put_request("board_c"),
        ];
        let stored = std::sync::Mutex::new(vec![]);

        let result = put_each_board(&requests, |request| {
            let stored = &stored;
            async move {
                if request.board == "board_a" {
                    return Err(Status::internal("Failed to insert messages in database"));
                }
                stored.lock().unwrap().push(request.board.clone());
                Ok(())
            }
        })
        .await;

        assert_eq!(*stored.lock().unwrap(), vec!["board_b", "board_c"]);
        let status = result.expect_err("the failed board is reported");
        assert_eq!(status.code(), tonic::Code::Internal);
        assert!(status.message().contains("board_a"));
        assert!(!status.message().contains("board_b"));
    }

    /// Every board is stored when no board fails.
    #[tokio::test]
    async fn put_each_board_stores_every_board() {
        let requests = vec![put_request("board_a"), put_request("board_b")];
        let stored = std::sync::Mutex::new(vec![]);

        let result = put_each_board(&requests, |request| {
            let stored = &stored;
            async move {
                stored.lock().unwrap().push(request.board.clone());
                Ok(())
            }
        })
        .await;

        assert!(result.is_ok());
        assert_eq!(*stored.lock().unwrap(), vec!["board_a", "board_b"]);
    }
}
