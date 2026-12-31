// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Reading boards over HTTP: a board the service serves reads as the same
//! board in memory does, and what the service can't serve is an outage.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use cryptography::utils::serialization::Serializable;
use sequent_core::types::ceremonies::{TallyBoardPhase, TallyFailureReason};
use serde_json::json;
use wbraid::board::transport::MemoryBoard;
use wbraid::messages::wire::schema_version;

use super::{assert_unusable, padded, Ceremony, Keyed, Tally};
use crate::board::BoardService;
use crate::ids::BoardName;
use crate::tally::TallyBoardReading;
use crate::tally_view::TallyView;
use crate::Ctx;

/// What the board service answers when a board's messages are listed.
#[derive(Clone)]
enum Listing {
    Messages(Vec<Vec<u8>>),
    Unavailable,
}

impl Listing {
    fn of(board: &MemoryBoard<Ctx>) -> Listing {
        Listing::Messages(
            board
                .snapshot()
                .iter()
                .map(|message| message.ser())
                .collect(),
        )
    }
}

/// A board service that serves some boards. It remembers which it was asked
/// for, and leaves it to the client to close a connection.
struct Service {
    boards: BoardService,
    asked_for: Arc<Mutex<Vec<String>>>,
    connections: Arc<AtomicUsize>,
}

impl Service {
    fn start(boards: &[(&BoardName, Listing)]) -> Service {
        let boards: Arc<HashMap<String, Listing>> = Arc::new(
            boards
                .iter()
                .map(|(name, listing)| (name.to_string(), listing.clone()))
                .collect(),
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let service = Service {
            boards: BoardService::new(&format!(
                "http://{}",
                listener.local_addr().unwrap()
            )),
            asked_for: Arc::default(),
            connections: Arc::default(),
        };
        let asked_for = Arc::clone(&service.asked_for);
        let connections = Arc::clone(&service.connections);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                connections.fetch_add(1, Ordering::SeqCst);
                let boards = Arc::clone(&boards);
                let asked_for = Arc::clone(&asked_for);
                std::thread::spawn(move || serve(stream, &boards, &asked_for));
            }
        });
        service
    }

    async fn read(&self, tally: &Tally<'_>) -> Result<TallyView> {
        let dkg = &tally.ceremony.dkg;
        self.boards
            .board(tally.board.name.clone())
            .fetch_tally_status(
                &self.boards.board(dkg.name.clone()),
                &dkg.configuration,
                &tally.board.input,
            )
            .await
    }

    fn times_asked_for(&self, board: &BoardName) -> usize {
        self.asked_for
            .lock()
            .unwrap()
            .iter()
            .filter(|asked| *asked == board.as_str())
            .count()
    }
}

/// Answers the requests of one connection until the client closes it.
fn serve(
    mut stream: TcpStream,
    boards: &HashMap<String, Listing>,
    asked_for: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    while let Some(request) = lines.next().transpose()? {
        for header in lines.by_ref() {
            if header?.is_empty() {
                break;
            }
        }
        // GET /boards/{board}/messages
        let board = request.split('/').nth(2).unwrap_or_default().to_string();
        let listing = &boards[&board];
        asked_for.lock().unwrap().push(board);
        answer(&mut stream, listing)?;
    }
    Ok(())
}

fn answer(stream: &mut TcpStream, listing: &Listing) -> std::io::Result<()> {
    let (status, body) = match listing {
        Listing::Unavailable => ("503 Service Unavailable", String::new()),
        Listing::Messages(messages) => {
            let messages: Vec<_> = messages
                .iter()
                .enumerate()
                .map(|(id, message)| {
                    json!({
                        "id": id.to_string(),
                        "content_type": {"message": STANDARD.encode(message)},
                        "version": schema_version(),
                        "download_url": null,
                    })
                })
                .collect();
            ("200 OK", json!({ "messages": messages }).to_string())
        }
    };
    // In one write, or the body would wait for the client's delayed
    // acknowledgement of the head.
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())
}

#[tokio::test]
async fn a_served_tally_reads_as_the_same_boards_in_memory() {
    let keyed = Keyed::new(3, 2).await;
    let payloads = [padded(b"one"), padded(b"two")];
    let tally =
        keyed.tally(&["trustee1", "trustee3"], keyed.ballots(&payloads));
    let dkg = &keyed.ceremony.dkg;
    let serve = || {
        Service::start(&[
            (&dkg.name, Listing::of(&keyed.ceremony.board)),
            (&tally.board.name, Listing::of(&tally.child)),
        ])
    };

    assert_eq!(
        serve().read(&tally).await.unwrap(),
        TallyView::BallotsPending
    );
    tally.post_ballots();
    let mut sessions = keyed.sessions(&tally).await;
    tally.run(&mut sessions).await;

    let service = serve();
    let view = service.read(&tally).await.unwrap();

    assert_eq!(
        view.reading(),
        TallyBoardReading::Phase(TallyBoardPhase::DECRYPTED)
    );
    assert_eq!(view, tally.view().await);
    assert_eq!(service.times_asked_for(&tally.board.name), 1);
    assert_eq!(service.times_asked_for(&dkg.name), 1);
}

#[tokio::test]
async fn a_served_key_generation_reads_as_the_same_board_in_memory() {
    let keyed = Keyed::new(3, 2).await;
    let dkg = &keyed.ceremony.dkg;
    let service =
        Service::start(&[(&dkg.name, Listing::of(&keyed.ceremony.board))]);

    let view = service
        .boards
        .board(dkg.name.clone())
        .fetch_dkg_status(dkg.configuration.hash())
        .await
        .unwrap();

    assert_eq!(view, keyed.ceremony.view().await);
    assert_eq!(service.times_asked_for(&dkg.name), 1);
}

/// A client keeps its connections to itself, so with a client per board there
/// would be at least as many connections as boards.
#[tokio::test]
async fn the_boards_of_a_service_share_its_connections() {
    const BOARDS: usize = 10;
    let ceremony = Ceremony::new(3, 2);
    let tallies: [_; BOARDS] = std::array::from_fn(|_| {
        Tally::fabricated(&ceremony, &["trustee1", "trustee2"])
    });
    let served: Vec<_> = tallies
        .iter()
        .map(|tally| (&tally.board.name, Listing::of(&tally.child)))
        .chain([(&ceremony.dkg.name, Listing::of(&ceremony.board))])
        .collect();
    let service = Service::start(&served);

    for tally in &tallies {
        assert_eq!(
            service.read(tally).await.unwrap(),
            TallyView::BallotsPosted
        );
    }

    let connections = service.connections.load(Ordering::SeqCst);
    assert!((1..BOARDS).contains(&connections), "{connections}");
}

/// Wherever a parent board carries them, its first Configuration is the one
/// that counts and any other is ignored.
#[tokio::test]
async fn the_first_configuration_of_the_parent_counts() {
    let keyed = Keyed::new(3, 2).await;
    let tally = keyed.tally(&["trustee1", "trustee2"], Vec::new());
    tally.post_ballots();
    let dkg = &keyed.ceremony.dkg;
    let own = dkg.configuration.to_bytes();
    let another = Ceremony::new(3, 2).dkg.configuration.to_bytes();
    let Listing::Messages(messages) = Listing::of(&keyed.ceremony.board) else {
        unreachable!("the board has messages");
    };
    let key_generation = &messages[1..];
    let read = |configurations: [&Vec<u8>; 2]| {
        let messages = key_generation
            .iter()
            .chain(configurations)
            .cloned()
            .collect();
        let service = Service::start(&[
            (&dkg.name, Listing::Messages(messages)),
            (&tally.board.name, Listing::of(&tally.child)),
        ]);
        let tally = &tally;
        async move { service.read(tally).await.unwrap() }
    };

    assert_eq!(read([&own, &another]).await, TallyView::BallotsPosted);
    assert_unusable(
        &read([&another, &own]).await,
        TallyFailureReason::BOARD_CONFIGURATION_MISMATCH,
    );
}

#[tokio::test]
async fn a_board_that_cannot_be_fetched_is_an_outage() {
    let ceremony = Ceremony::new(3, 2);
    let tally = Tally::fabricated(&ceremony, &["trustee1", "trustee2"]);
    let parent = Listing::of(&ceremony.board);
    let child = Listing::of(&tally.child);
    let garbled = Listing::Messages(vec![b"not a message".to_vec()]);
    let read = |parent: &Listing, child: &Listing| {
        let service = Service::start(&[
            (&ceremony.dkg.name, parent.clone()),
            (&tally.board.name, child.clone()),
        ]);
        let tally = &tally;
        async move { service.read(tally).await }
    };

    assert_eq!(
        read(&parent, &child).await.unwrap(),
        TallyView::BallotsPosted
    );
    for (parent, child, expected) in [
        (&Listing::Unavailable, &child, "HTTP 503"),
        (&parent, &Listing::Unavailable, "HTTP 503"),
        (&garbled, &child, "failed to deserialize wire message"),
        (&parent, &garbled, "failed to deserialize wire message"),
        (&child, &child, "has no Configuration message"),
        (
            &Listing::Messages(Vec::new()),
            &child,
            "has no Configuration message",
        ),
    ] {
        let error = read(parent, child).await.unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}
