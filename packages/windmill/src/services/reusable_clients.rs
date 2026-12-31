// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Connections shared by the many short jobs of one task, so that each job
//! does not open its own: a tally of an event with tens of thousands of areas
//! posts a board message per area.

use anyhow::Result;
use b3::client::pgsql::PgsqlB3Client;
use std::future::Future;
use std::sync::Mutex;

/// A connection that can tell whether it is still usable.
pub trait Reusable {
    fn is_closed(&self) -> bool;
}

impl Reusable for PgsqlB3Client {
    fn is_closed(&self) -> bool {
        PgsqlB3Client::is_closed(self)
    }
}

/// Idle connections. A job takes one, or opens a new one when none is idle,
/// and gives it back only once it has used it without error, so a connection
/// left in an unknown state is dropped rather than reused. At most as many
/// connections are open as jobs run at once.
pub struct ReusableClients<T> {
    idle: Mutex<Vec<T>>,
}

impl<T> Default for ReusableClients<T> {
    fn default() -> Self {
        ReusableClients {
            idle: Mutex::new(Vec::new()),
        }
    }
}

impl<T: Reusable> ReusableClients<T> {
    /// An idle open connection, or a new one from `open`.
    pub async fn take<F, Fut>(&self, open: F) -> Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let idle = {
            let mut idle = self
                .idle
                .lock()
                .map_err(|_| anyhow::anyhow!("Idle connections lock poisoned"))?;
            let mut found = None;
            while let Some(client) = idle.pop() {
                if !client.is_closed() {
                    found = Some(client);
                    break;
                }
            }
            found
        };
        match idle {
            Some(client) => Ok(client),
            None => open().await,
        }
    }

    /// Makes `client` available to the next job, unless it is closed.
    pub fn give_back(&self, client: T) {
        if client.is_closed() {
            return;
        }
        if let Ok(mut idle) = self.idle.lock() {
            idle.push(client);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct FakeClient {
        id: usize,
        closed: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Reusable for FakeClient {
        fn is_closed(&self) -> bool {
            self.closed.load(Ordering::SeqCst)
        }
    }

    struct Opener {
        opened: AtomicUsize,
    }

    impl Opener {
        fn new() -> Self {
            Opener {
                opened: AtomicUsize::new(0),
            }
        }

        async fn open(&self) -> Result<FakeClient> {
            Ok(FakeClient {
                id: self.opened.fetch_add(1, Ordering::SeqCst),
                closed: Arc::new(false.into()),
            })
        }
    }

    #[tokio::test]
    async fn sequential_jobs_share_one_connection() {
        let clients = ReusableClients::default();
        let opener = Opener::new();
        for _ in 0..1_000 {
            let client = clients.take(|| opener.open()).await.unwrap();
            assert_eq!(client.id, 0);
            clients.give_back(client);
        }
        assert_eq!(opener.opened.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn concurrent_jobs_open_one_connection_each() {
        let clients = ReusableClients::default();
        let opener = Opener::new();
        let first = clients.take(|| opener.open()).await.unwrap();
        let second = clients.take(|| opener.open()).await.unwrap();
        assert_ne!(first.id, second.id);
        clients.give_back(first);
        clients.give_back(second);
        let _ = clients.take(|| opener.open()).await.unwrap();
        let _ = clients.take(|| opener.open()).await.unwrap();
        assert_eq!(opener.opened.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_connection_not_given_back_is_not_reused() {
        let clients = ReusableClients::default();
        let opener = Opener::new();
        let failed = clients.take(|| opener.open()).await.unwrap();
        drop(failed);
        let next = clients.take(|| opener.open()).await.unwrap();
        assert_eq!(next.id, 1);
    }

    #[tokio::test]
    async fn a_closed_connection_is_replaced() {
        let clients = ReusableClients::default();
        let opener = Opener::new();
        let client = clients.take(|| opener.open()).await.unwrap();
        let closed = Arc::clone(&client.closed);
        clients.give_back(client);
        closed.store(true, Ordering::SeqCst);
        let next = clients.take(|| opener.open()).await.unwrap();
        assert_eq!(next.id, 1);

        // Closed before it was given back: not kept either.
        next.closed.store(true, Ordering::SeqCst);
        clients.give_back(next);
        assert_eq!(clients.take(|| opener.open()).await.unwrap().id, 2);
    }

    #[tokio::test]
    async fn an_error_opening_is_returned() {
        let clients: ReusableClients<FakeClient> = ReusableClients::default();
        let result = clients
            .take(|| async { Err(anyhow::anyhow!("refused")) })
            .await;
        assert!(result.is_err());
    }
}
