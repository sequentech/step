// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::support::{Site, all, flow, person};
use futures_util::future::BoxFuture;
use ironkeep::{
    Extension,
    ik_core::Result,
    ik_login::{self, Kind, Move, Page, Turn, extend::Step},
    ik_web::Params,
};
use sequent_links::one_time::{self, Standing};
use serde_json::json;

/// Waits for the link of a message, which its page shows.
struct Message;

impl Step for Message {
    fn id(&self) -> &'static str {
        "test-message"
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            if one_time::standing(turn) == Standing::Opened {
                return Ok(Move::Pass);
            }
            let claims = one_time::expect(turn, "the message");
            let link = turn.make_link(one_time::KIND, claims, 60).await?;
            Ok(Page::new(Kind::Own("test-message"), "Wait").text(link).form(Vec::new(), Vec::new()).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, _: &'a Params) -> BoxFuture<'a, Result<Move>> {
        self.start(turn)
    }
}

const STEPS: Extension = Extension {
    name: "test",
    login: ik_login::extend::Extension { steps: &[&Message], ..ik_login::extend::Extension::NONE },
    ..Extension::NONE
};

#[tokio::test]
async fn the_login_goes_on_where_somebody_opens_the_link() {
    ironkeep::install(vec![sequent_links::EXTENSION, STEPS]);
    let rows = json!([["R", "auth-username-password-form"], ["R", "test-message"]]);
    let site = Site::new(all([json!({"users": [person("ada", json!({}))]}), flow(&rows)])).await;

    let mut first = site.browser();
    let page = first.start().await;
    let waiting = first.answer(&page, &[("username", "ada"), ("password", "pw")]).await;
    assert_eq!(waiting.kind(), "test-message", "{waiting:?}");
    let link = waiting.page["text"].as_str().unwrap();

    // The program for mails has a browser of its own. Programs that look for dangerous mails only open the link.
    let mut other = site.browser();
    let question = other.get(link).await;
    assert_eq!((question.status, question.kind()), (200, "info"), "{question:?}");
    let shown = other.answer(&question, &[]).await;
    assert!(shown.is_in(), "{shown:?}");

    // It is not the login of the first browser any more, and the link has done its work.
    assert_ne!(first.get(&waiting.address).await.kind(), "test-message");
    let again = site.browser().get(link).await;
    assert_eq!((again.status, again.kind()), (400, "error"), "{again:?}");

    // Whoever opens it in the browser that waits is not asked.
    let mut same = site.browser();
    let page = same.start().await;
    let waiting = same.answer(&page, &[("username", "ada"), ("password", "pw")]).await;
    assert!(same.get(waiting.page["text"].as_str().unwrap()).await.is_in());
}
