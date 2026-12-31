// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Answers of another server that count for a few minutes, by the name of a realm.

use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared},
};
use ironkeep::ik_core::App;
use std::{
    collections::HashMap,
    fmt::Display,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// Milliseconds for which an answer counts.
const USABLE: i64 = 5 * 60_000;
/// From this age on, somebody asks again while the others go on with what is there. So nobody waits in a realm in which
/// people log in all the time.
const FRESH: i64 = 4 * 60_000;

/// Those who need the same answer at the same time ask only once, and share what comes of it. After a failure, the next one
/// asks again.
pub(super) struct Kept<T>(Arc<Mutex<State<T>>>);

struct State<T> {
    /// With the millisecond in which they came.
    known: HashMap<String, (Arc<T>, i64)>,
    asking: HashMap<String, Shared<BoxFuture<'static, ()>>>,
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(State { known: HashMap::new(), asking: HashMap::new() })))
    }
}

impl<T: Send + Sync + 'static> Kept<T> {
    fn state(&self) -> MutexGuard<'_, State<T>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is known, after [`Self::refresh`].
    pub(super) fn get(&self, realm: &str) -> Option<Arc<T>> {
        self.state().known.get(realm).map(|(answer, _)| Arc::clone(answer))
    }

    /// Sees to it that there is an answer that counts, if the other server gives one. `ask` has to come to an end.
    pub(super) async fn refresh<E: Display>(
        &self,
        app: &App,
        realm: &str,
        ask: impl Future<Output = Result<T, E>> + Send + 'static,
    ) {
        let asking = {
            let (now, mut state) = (app.clock.millis(), self.state());
            let age = state.known.get(realm).map_or(i64::MAX, |(_, at)| now.saturating_sub(*at));
            if age < FRESH {
                return;
            }
            // Those that came to an end without a result.
            state.asking.retain(|_, asking| asking.peek().is_none());
            let asking = state.asking.entry(realm.to_owned()).or_insert_with(|| {
                let (kept, app, realm) = (Self(Arc::clone(&self.0)), app.clone(), realm.to_owned());
                // It goes on if whoever has asked first leaves.
                let task = tokio::spawn(async move {
                    let answer = ask.await;
                    kept.keep(&realm, answer, app.clock.millis());
                });
                task.map(drop).boxed().shared()
            });
            if age < USABLE {
                return;
            }
            asking.clone()
        };
        asking.await;
    }

    fn keep<E: Display>(&self, realm: &str, answer: Result<T, E>, now: i64) {
        let mut state = self.state();
        state.asking.remove(realm);
        // After a failure, an earlier one stays as long as it counts. Somebody may be about to use those of other realms.
        let longest = |name: &str| if name == realm { USABLE } else { 2 * USABLE };
        state.known.retain(|name, (_, at)| now.saturating_sub(*at) < longest(name));
        match answer {
            Ok(answer) => drop(state.known.insert(realm.to_owned(), (Arc::new(answer), now))),
            Err(problem) => tracing::error!(realm, %problem, "nobody knows the elections of an event, or of its areas"),
        }
    }
}
