// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::audit;
use crate::services::authorization::{
    authorize, authorize_keys_ceremony_permission_labels,
    authorize_tally_custody_permission_labels,
};
use crate::services::dependencies::HarvestServices;
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use protocol_board::{TrusteeActionResult, TrusteeEventUpdates};
use rocket::{http::Status, serde::json::Json, State};
use sequent_core::services::connection::BearerToken;
use sequent_core::{services::jwt::JwtClaims, types::permissions::Permissions};
use serde::Serialize;
use windmill::services::trustee_registration::{
    self, TrusteeKeysError, TrusteeKeysRegistration, TRUSTEE_KEYS_REGISTERED,
};
use windmill::services::trustee_updates::{
    self, ServerCustodyInput, ServerCustodyReply, TrusteeRunnerRequired,
};
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;

#[derive(Serialize)]
pub struct ActionAcknowledgement {
    accepted: bool,
}

fn authorization(claims: &JwtClaims) -> Result<(), JsonError> {
    authorize(
        claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TRUSTEE_CEREMONY],
    )
    .map_err(refusal)
}

#[get("/trustee/event-updates")]
pub async fn trustee_event_updates(
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<TrusteeEventUpdates>, JsonError> {
    authorization(&claims)?;
    let mut db = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(internal)?;
    let tx = db.transaction().await.map_err(internal)?;
    let updates = trustee_updates::event_updates(&tx, &claims)
        .await
        .map_err(internal)?;
    Ok(Json(updates))
}

#[derive(Serialize)]
pub struct TrusteeKeysRegistrationReply {
    status: String,
}

/// A trustee runner whose keys are sealed registers the public keys of the
/// identity new keys ceremonies take.
#[post("/trustee/register-keys", format = "json", data = "<body>")]
pub async fn register_trustee_keys(
    body: Json<TrusteeKeysRegistration>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<TrusteeKeysRegistrationReply>, JsonError> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TRUSTEE_KEYS_REGISTER],
    )
    .map_err(refusal)?;
    let mut db = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(internal)?;
    let tx = db.transaction().await.map_err(internal)?;
    let status = match trustee_registration::register_trustee_keys(
        &tx,
        &claims,
        body.into_inner(),
    )
    .await
    {
        Ok(_) => {
            tx.commit().await.map_err(internal)?;
            TRUSTEE_KEYS_REGISTERED
        }
        Err(error) => error
            .downcast_ref::<TrusteeKeysError>()
            .and_then(|error| error.registration_status())
            .ok_or_else(|| refused(error))?,
    };
    Ok(Json(TrusteeKeysRegistrationReply {
        status: status.to_string(),
    }))
}

/// An authenticated file upload requests work, never a ceremony completion.
/// A sealed keys file also passes the member's step-up token on to the
/// trustee's runner.
#[post("/trustee/request-server-custody", format = "json", data = "<body>")]
pub async fn request_server_custody(
    body: Json<ServerCustodyInput>,
    bearer: BearerToken,
    services: &State<HarvestServices>,
) -> Result<Json<ServerCustodyReply>, JsonError> {
    let claims = &bearer.claims;
    authorization(claims)?;
    let mut db = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(internal)?;
    let tx = db.transaction().await.map_err(internal)?;
    audit::act_for(&tx, claims).await.map_err(refusal)?;
    if let Some(id) = &body.tally_session_id {
        authorize_tally_custody_permission_labels(
            &tx,
            claims,
            &body.election_event_id,
            id,
        )
        .await
        .map_err(refusal)?;
    } else if let Some(id) = &body.keys_ceremony_id {
        authorize_keys_ceremony_permission_labels(
            &tx,
            claims,
            &body.election_event_id,
            id,
        )
        .await
        .map_err(refusal)?;
    }
    let token = body
        .sealed_trustee_keys_json
        .as_ref()
        .map(|_| bearer.token());
    let reply =
        trustee_updates::request_server_custody(&tx, claims, &body, token)
            .await
            .map_err(refused)?;
    tx.commit().await.map_err(internal)?;
    kick_audit_log_outbox();
    Ok(Json(reply))
}

/// Store a verified server proof for the operator's existing approval flow.
#[post("/trustee/action-result", format = "json", data = "<body>")]
pub async fn submit_trustee_action_result(
    body: Json<TrusteeActionResult>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<ActionAcknowledgement>, JsonError> {
    authorization(&claims)?;
    let mut db = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(internal)?;
    let tx = db.transaction().await.map_err(internal)?;
    audit::act_for(&tx, &claims).await.map_err(refusal)?;
    trustee_updates::submit_action_result(&tx, &claims, &body)
        .await
        .map_err(refused)?;
    tx.commit().await.map_err(internal)?;
    kick_audit_log_outbox();
    Ok(Json(ActionAcknowledgement { accepted: true }))
}

fn refusal((status, reason): (Status, String)) -> JsonError {
    let code = if status == Status::Unauthorized || status == Status::Forbidden
    {
        ErrorCode::Unauthorized
    } else {
        ErrorCode::InvalidTrusteeAction
    };
    ErrorResponse::new(status, &reason, code)
}

fn internal(error: impl std::fmt::Display) -> JsonError {
    tracing::error!("Trustee updates failed: {error}");
    ErrorResponse::new(
        Status::InternalServerError,
        "The trustee update service is unavailable",
        ErrorCode::InternalServerError,
    )
}
fn refused(error: anyhow::Error) -> JsonError {
    if error.is::<TrusteeRunnerRequired>() {
        return ErrorResponse::new(
            Status::Forbidden,
            &error.to_string(),
            ErrorCode::Unauthorized,
        );
    }
    let code = match error.downcast_ref::<TrusteeKeysError>() {
        Some(TrusteeKeysError::StepUp) => ErrorCode::TrusteeKeysStepUpRequired,
        Some(TrusteeKeysError::WrongFile) => ErrorCode::TrusteeKeysWrongFile,
        Some(TrusteeKeysError::CustodyMismatch) => {
            ErrorCode::TrusteeKeysCustodyMismatch
        }
        Some(TrusteeKeysError::SealedKeysPending) => {
            ErrorCode::SealedKeysPending
        }
        _ => ErrorCode::InvalidTrusteeAction,
    };
    ErrorResponse::new(Status::BadRequest, &error.to_string(), code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[get("/refusal")]
    fn refusal_route() -> JsonError {
        refused(anyhow::anyhow!(
            "The ceremony file does not match this trustee and key ceremony"
        ))
    }

    #[rocket::async_test]
    async fn refusals_use_the_json_contract_hasura_forwards_to_the_portal() {
        let client = rocket::local::asynchronous::Client::tracked(
            rocket::build().mount("/", routes![refusal_route]),
        )
        .await
        .unwrap();
        let response = client.get("/refusal").dispatch().await;
        assert_eq!(response.status(), Status::BadRequest);
        let body = response
            .into_json::<serde_json::Value>()
            .await
            .expect("Hasura JSON webhook error");
        assert_eq!(
            body["message"],
            "The ceremony file does not match this trustee and key ceremony"
        );
    }

    #[test]
    fn sealed_keys_refusals_carry_the_codes_the_portal_reads() {
        for (error, code) in [
            (TrusteeKeysError::StepUp, "trustee-keys-step-up-required"),
            (TrusteeKeysError::WrongFile, "trustee-keys-wrong-file"),
            (
                TrusteeKeysError::CustodyMismatch,
                "trustee-keys-custody-mismatch",
            ),
            (TrusteeKeysError::SealedKeysPending, "sealed-keys-pending"),
            (TrusteeKeysError::KeysInUse, "InvalidTrusteeAction"),
        ] {
            let rocket::response::status::Custom(status, Json(body)) =
                refused(anyhow::Error::from(error));
            assert_eq!(status, Status::BadRequest);
            assert_eq!(body.extensions.code, code, "{error:?}");
        }
    }

    fn bearer_header(
        event: &crate::route_services::rows::Event,
        role: Permissions,
        trustee: &str,
    ) -> rocket::http::Header<'static> {
        let mut claims =
            crate::test_claims::Claims::new(&event.tenant_id, "trustee-user")
                .roles([role])
                .build();
        claims.trustee = Some(trustee.into());
        rocket::http::Header::new(
            "Authorization",
            format!(
                "Bearer {}",
                crate::test_claims::signing::token(
                    &serde_json::to_value(claims).unwrap()
                )
            ),
        )
    }

    fn trustee_header(
        event: &crate::route_services::rows::Event,
    ) -> rocket::http::Header<'static> {
        bearer_header(event, Permissions::TRUSTEE_CEREMONY, "alice")
    }

    fn runner_header(
        event: &crate::route_services::rows::Event,
    ) -> rocket::http::Header<'static> {
        bearer_header(event, Permissions::TRUSTEE_KEYS_REGISTER, "carol")
    }

    async fn post_with(
        client: &rocket::local::asynchronous::Client,
        header: rocket::http::Header<'static>,
        path: &str,
        body: &serde_json::Value,
    ) -> (Status, serde_json::Value) {
        crate::route_services::json(
            client
                .post(path)
                .header(rocket::http::ContentType::JSON)
                .header(header)
                .body(body.to_string())
                .dispatch()
                .await,
        )
        .await
    }

    async fn custody_post(
        client: &rocket::local::asynchronous::Client,
        event: &crate::route_services::rows::Event,
        path: &str,
        body: &serde_json::Value,
    ) -> (Status, serde_json::Value) {
        post_with(client, trustee_header(event), path, body).await
    }

    #[rocket::async_test]
    async fn authenticated_custody_actions_are_durable_and_do_not_confirm_human_custody(
    ) {
        use crate::route_services::{rows, Services};
        use protocol_board::{
            generate_manager, Committee, CustodyRequest, DkgBoard,
            RawTrusteeRecord, TrusteeSecrets,
        };
        use serde_json::{json, Value};
        use uuid::Uuid;

        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let tenant = Uuid::parse_str(&event.tenant_id).unwrap();
        let event_id = Uuid::parse_str(&event.election_event_id).unwrap();
        let keys_id = Uuid::new_v4();
        let trustee_ids = [Uuid::new_v4(), Uuid::new_v4()];
        let secrets = TrusteeSecrets::generate();
        let public = secrets.public_keys().unwrap();
        let peer = TrusteeSecrets::generate().public_keys().unwrap();
        let committee = Committee::new(&[
            RawTrusteeRecord {
                name: "alice".into(),
                signing_public_key: Some(public.signing_public_key.clone()),
                share_encryption_public_key: Some(
                    public.share_encryption_public_key.clone(),
                ),
            },
            RawTrusteeRecord {
                name: "bob".into(),
                signing_public_key: Some(peer.signing_public_key),
                share_encryption_public_key: Some(
                    peer.share_encryption_public_key,
                ),
            },
        ])
        .unwrap();
        let board = DkgBoard::new(&keys_id, &generate_manager(), &committee, 2)
            .unwrap();
        rows::execute(&services.hasura, "UPDATE sequent_backend.election_event SET encryption_protocol='RSA256' WHERE id=$1", &[&event_id]).await;
        for (id, name) in trustee_ids.iter().zip(["alice", "bob"]) {
            rows::execute(&services.hasura, "INSERT INTO sequent_backend.trustee(id,tenant_id,name) VALUES ($1,$2,$3)", &[id,&tenant,&name]).await;
        }
        let initial_status = json!({"public_key": "verified-joint-key", "public_key_hash": "verified-hash", "logs": [], "trustees": [{"name": "alice", "status": "CUSTODY_REQUEST_RETRIEVED"}, {"name": "bob", "status": "KEY_GENERATED"}]});
        rows::execute(&services.hasura, "INSERT INTO sequent_backend.keys_ceremony(id,tenant_id,election_event_id,trustee_ids,threshold,status,execution_status) VALUES ($1,$2,$3,$4,2,$5,'IN_PROGRESS')", &[&keys_id,&tenant,&event_id,&trustee_ids.to_vec(),&initial_status]).await;
        rows::execute(&services.hasura, "INSERT INTO sequent_backend.protocol_board(id,tenant_id,election_event_id,keys_ceremony_id,name,manager_message) VALUES ($1,$2,$3,$4,$5,$6)", &[&Uuid::new_v4(),&tenant,&event_id,&keys_id,&board.name.as_str(),&board.configuration.to_bytes()]).await;
        let request = CustodyRequest {
            tenant_id: event.tenant_id.clone(),
            election_event_id: event.election_event_id.clone(),
            keys_ceremony_id: keys_id.to_string(),
            tally_session_id: None,
            trustee_name: "alice".into(),
            signing_public_key: public.signing_public_key,
            share_encryption_public_key: public.share_encryption_public_key,
        };
        let input = json!({"election_event_id": event.election_event_id, "keys_ceremony_id": keys_id, "custody_request_json": serde_json::to_string(&request).unwrap()});
        assert_eq!(
            custody_post(
                &client,
                &event,
                "/trustee/request-server-custody",
                &input
            )
            .await,
            (Status::Ok, json!({"status":"PENDING"}))
        );
        let (status, updates) = crate::route_services::json(
            client
                .get("/trustee/event-updates")
                .header(trustee_header(&event))
                .dispatch()
                .await,
        )
        .await;
        assert_eq!(status, Status::Ok);
        assert_eq!(updates["actions"].as_array().unwrap().len(), 1);
        let action = &updates["actions"][0];
        assert_eq!(action["kind"], "CREATE_CUSTODY_PROOF");
        assert_eq!(action["request"], serde_json::to_value(&request).unwrap());
        let proof = request.attest(&secrets).unwrap();
        let mut wrong_proof: Value = serde_json::from_str(&proof).unwrap();
        wrong_proof["request"]["tenant_id"] = json!("another-tenant");
        let mut result = json!({"id":action["id"],"request":request,"status":"READY","custody_proof_json":wrong_proof.to_string()});
        let (status, error) =
            custody_post(&client, &event, "/trustee/action-result", &result)
                .await;
        assert_eq!(status, Status::BadRequest);
        assert_eq!(error["message"], "Invalid server custody proof");
        result["custody_proof_json"] = json!(proof);
        assert_eq!(
            custody_post(&client, &event, "/trustee/action-result", &result)
                .await,
            (Status::Ok, json!({"accepted":true}))
        );
        let (status, ready) = custody_post(
            &client,
            &event,
            "/trustee/request-server-custody",
            &input,
        )
        .await;
        assert_eq!(status, Status::Ok);
        assert_eq!(ready["status"], "READY");
        assert!(request
            .verifies(ready["custody_proof_json"].as_str().unwrap())
            .unwrap());
        let sealed = json!({"election_event_id": event.election_event_id, "keys_ceremony_id": keys_id, "sealed_trustee_keys_json": "{}"});
        let (status, error) = custody_post(
            &client,
            &event,
            "/trustee/request-server-custody",
            &sealed,
        )
        .await;
        assert_eq!(status, Status::BadRequest);
        assert_eq!(error["extensions"]["code"], "trustee-keys-wrong-file");
        let row = services.hasura.get().await.unwrap().query_one("SELECT execution_status,status FROM sequent_backend.keys_ceremony WHERE id=$1", &[&keys_id]).await.unwrap();
        assert_eq!(row.get::<_, String>(0), "IN_PROGRESS");
        assert_eq!(row.get::<_, Value>(1), initial_status);
    }

    #[rocket::async_test]
    async fn a_shared_trustee_does_not_grant_custody_in_another_post() {
        use crate::route_services::{rows, Services};
        use serde_json::json;
        use uuid::Uuid;

        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let tenant = Uuid::parse_str(&event.tenant_id).unwrap();
        let event_id = Uuid::parse_str(&event.election_event_id).unwrap();
        let keys = Uuid::new_v4();
        let election = Uuid::new_v4();
        let tally = Uuid::new_v4();
        let west = "fixture-post-west".to_string();
        let east = "fixture-post-east".to_string();
        rows::execute(&services.hasura,
            "INSERT INTO sequent_backend.keys_ceremony(id,tenant_id,election_event_id,trustee_ids,threshold,permission_label) VALUES ($1,$2,$3,$4,2,$5)",
            &[&keys, &tenant, &event_id, &Vec::<Uuid>::new(), &Some(vec![west.clone()])],
        ).await;
        rows::execute(&services.hasura,
            "INSERT INTO sequent_backend.election(id,tenant_id,election_event_id,keys_ceremony_id,permission_label) VALUES ($1,$2,$3,$4,$5)",
            &[&election, &tenant, &event_id, &keys, &east],
        ).await;
        rows::execute(&services.hasura,
            "INSERT INTO sequent_backend.tally_session(id,tenant_id,election_event_id,keys_ceremony_id,election_ids,threshold) VALUES ($1,$2,$3,$4,$5,2)",
            &[&tally, &tenant, &event_id, &keys, &vec![election]],
        ).await;

        let label_claims = |labels: &[&str]| {
            let mut claims = crate::test_claims::Claims::new(
                &event.tenant_id,
                "same-trustee-member",
            )
            .roles([Permissions::TRUSTEE_CEREMONY])
            .permission_labels(labels)
            .build();
            claims.trustee = Some("trustee1".into());
            claims
        };
        let header = |claims: &JwtClaims| {
            rocket::http::Header::new(
                "Authorization",
                format!(
                    "Bearer {}",
                    crate::test_claims::signing::token(
                        &serde_json::to_value(claims).unwrap()
                    )
                ),
            )
        };
        let keys_input = json!({"election_event_id": event.election_event_id, "keys_ceremony_id": keys});
        let with_file = json!({"election_event_id": event.election_event_id, "keys_ceremony_id": keys, "sealed_trustee_keys_json": "{}"});
        let confirmation = json!({"election_event_id": event.election_event_id, "keys_ceremony_id": keys, "custody_proof_json": "{}"});
        let tally_input = json!({"election_event_id": event.election_event_id, "tally_session_id": tally});
        // One missing label still refuses: the member must cover every election
        // in a shared ceremony. Both stored and currently assigned labels count.
        for labels in [&[west.as_str()][..], &[east.as_str()][..]] {
            let claims = label_claims(labels);
            for (path, body) in [
                ("/get-custody-request", &keys_input),
                ("/trustee/request-server-custody", &with_file),
                ("/confirm-key-custody", &confirmation),
                ("/custody-proof-signature-status", &keys_input),
            ] {
                let response = client
                    .post(path)
                    .header(rocket::http::ContentType::JSON)
                    .header(header(&claims))
                    .body(body.to_string())
                    .dispatch()
                    .await;
                assert_eq!(
                    response.status(),
                    Status::Forbidden,
                    "{path}: {labels:?}"
                );
            }
        }
        let response = client
            .post("/custody-proof-signature-status")
            .header(rocket::http::ContentType::JSON)
            .header(header(&label_claims(&[west.as_str()])))
            .body(tally_input.to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Forbidden);

        let mut db = services.hasura.get().await.unwrap();
        let tx = db.transaction().await.unwrap();
        authorize_keys_ceremony_permission_labels(
            &tx,
            &label_claims(&[west.as_str(), east.as_str()]),
            &event.election_event_id,
            &keys.to_string(),
        )
        .await
        .unwrap();
    }

    #[rocket::async_test]
    async fn human_members_cannot_use_sealed_trustee_runner_routes() {
        use crate::route_services::{rows, Services};
        use protocol_board::BoardName;
        use sequent_core::types::trustee_keys::TRUSTEE_KEYS_CUSTODY_ANNOTATION;
        use serde_json::json;
        use uuid::Uuid;

        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let annotations =
            json!({TRUSTEE_KEYS_CUSTODY_ANNOTATION: "HSM_SEALED"});
        rows::execute(
            &services.hasura,
            "INSERT INTO sequent_backend.trustee(id,tenant_id,name,annotations) VALUES ($1,$2,'alice',$3)",
            &[&Uuid::new_v4(), &Uuid::parse_str(&event.tenant_id).unwrap(), &annotations],
        ).await;
        let board = BoardName::for_dkg(&Uuid::new_v4());
        let (status, updates) = crate::route_services::json(
            client
                .get("/trustee/event-updates")
                .header(trustee_header(&event))
                .dispatch()
                .await,
        )
        .await;
        assert_eq!(status, Status::Ok);
        assert_eq!(updates["actions"], json!([]));
        assert_eq!(updates["boards"], json!([]));
        assert_eq!(
            client
                .get("/trustee/boards")
                .header(trustee_header(&event))
                .dispatch()
                .await
                .status(),
            Status::Forbidden,
        );
        for (path, body) in [
            (
                "/trustee/boards/report".to_owned(),
                json!({"board": board.as_str(), "kind": "HALTED", "detail": "test"}),
            ),
            (format!("/b4/boards/{board}/messages/initiate"), json!({})),
        ] {
            let response = client
                .post(path.as_str())
                .header(rocket::http::ContentType::JSON)
                .header(trustee_header(&event))
                .body(body.to_string())
                .dispatch()
                .await;
            assert_eq!(response.status(), Status::Forbidden, "{path}");
        }
        let mut runner =
            crate::test_claims::Claims::new(&event.tenant_id, "runner")
                .roles([
                    Permissions::TRUSTEE_CEREMONY,
                    Permissions::TRUSTEE_KEYS_REGISTER,
                ])
                .azp("trustee-runner-alice")
                .build();
        runner.trustee = Some("alice".into());
        let header = rocket::http::Header::new(
            "Authorization",
            format!(
                "Bearer {}",
                crate::test_claims::signing::token(
                    &serde_json::to_value(runner).unwrap()
                ),
            ),
        );
        assert_eq!(
            client
                .get("/trustee/boards")
                .header(header)
                .dispatch()
                .await
                .status(),
            Status::Ok
        );
    }

    #[rocket::async_test]
    async fn a_runner_registers_its_sealed_keys_until_a_running_ceremony_uses_them(
    ) {
        use crate::route_services::{rows, Services};
        use protocol_board::TrusteeSecrets;
        use serde_json::json;
        use uuid::Uuid;

        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let tenant = Uuid::parse_str(&event.tenant_id).unwrap();
        let event_id = Uuid::parse_str(&event.election_event_id).unwrap();
        let public = TrusteeSecrets::generate().public_keys().unwrap();
        let mut body = json!({
            "signing_public_key": public.signing_public_key,
            "share_encryption_public_key": public.share_encryption_public_key,
            "keys_custody": "HSM_SEALED",
        });
        let path = "/trustee/register-keys";
        assert_eq!(
            post_with(&client, runner_header(&event), path, &body).await,
            (Status::Ok, json!({"status": "REGISTERED"}))
        );
        let row = services.hasura.get().await.unwrap().query_one("SELECT id,public_key,share_encryption_public_key FROM sequent_backend.trustee WHERE tenant_id=$1 AND name='carol'", &[&tenant]).await.unwrap();
        assert_eq!(row.get::<_, String>(1), public.signing_public_key);
        assert_eq!(row.get::<_, String>(2), public.share_encryption_public_key);
        let carol: Uuid = row.get(0);
        let binding = "SELECT trustee_name,signing_public_key,share_encryption_public_key FROM sequent_backend.trustee_runner_binding WHERE tenant_id=$1 AND trustee_id=$2";
        let bound = services
            .hasura
            .get()
            .await
            .unwrap()
            .query_one(binding, &[&tenant, &carol])
            .await
            .unwrap();
        assert_eq!(bound.get::<_, String>(0), "carol");
        assert_eq!(bound.get::<_, String>(1), public.signing_public_key);
        assert_eq!(
            bound.get::<_, String>(2),
            public.share_encryption_public_key
        );
        rows::execute(&services.hasura, "INSERT INTO sequent_backend.keys_ceremony(id,tenant_id,election_event_id,trustee_ids,threshold,status,execution_status) VALUES ($1,$2,$3,$4,2,$5,'IN_PROGRESS')", &[&Uuid::new_v4(),&tenant,&event_id,&vec![carol, Uuid::new_v4()],&json!({"logs": [], "trustees": []})]).await;
        // The same current pair, registered again while a ceremony runs,
        // changes nothing and is taken.
        assert_eq!(
            post_with(&client, runner_header(&event), path, &body).await,
            (Status::Ok, json!({"status": "REGISTERED"}))
        );
        // A different pair is refused while the ceremony uses the row's.
        let other = TrusteeSecrets::generate().public_keys().unwrap();
        let mut different = body.clone();
        different["signing_public_key"] = json!(other.signing_public_key);
        assert_eq!(
            post_with(&client, runner_header(&event), path, &different).await,
            (Status::Ok, json!({"status": "TRUSTEE_KEYS_IN_USE"}))
        );
        let kept = services.hasura.get().await.unwrap().query_one("SELECT id,public_key,share_encryption_public_key FROM sequent_backend.trustee WHERE tenant_id=$1 AND name='carol'", &[&tenant]).await.unwrap();
        assert_eq!(kept.get::<_, Uuid>(0), carol);
        assert_eq!(kept.get::<_, String>(1), public.signing_public_key);
        let bound = services
            .hasura
            .get()
            .await
            .unwrap()
            .query_one(binding, &[&tenant, &carol])
            .await
            .unwrap();
        assert_eq!(bound.get::<_, String>(1), public.signing_public_key);
        body["keys_custody"] = json!("SELF_HELD");
        let (status, error) =
            post_with(&client, runner_header(&event), path, &body).await;
        assert_eq!(status, Status::BadRequest);
        assert_eq!(
            error["extensions"]["code"],
            "trustee-keys-custody-mismatch"
        );
    }

    #[rocket::async_test]
    async fn authenticated_action_routes_hide_backend_connection_errors() {
        use crate::route_services::{rows::Event, Services};
        use serde_json::json;
        let services = Services::without_database();
        let client = services.client().await;
        let event = Event {
            tenant_id: uuid::Uuid::new_v4().to_string(),
            election_event_id: uuid::Uuid::new_v4().to_string(),
        };
        let request = json!({"tenant_id":event.tenant_id,"election_event_id":event.election_event_id,"keys_ceremony_id":uuid::Uuid::new_v4(),"trustee_name":"alice","signing_public_key":"signing","share_encryption_public_key":"encryption"});
        let mut responses = vec![
            crate::route_services::json(
                client
                    .get("/trustee/event-updates")
                    .header(trustee_header(&event))
                    .dispatch()
                    .await,
            )
            .await,
        ];
        for (path, body) in [
            (
                "/trustee/request-server-custody",
                json!({"election_event_id":event.election_event_id,"keys_ceremony_id":request["keys_ceremony_id"],"custody_request_json":request.to_string()}),
            ),
            (
                "/trustee/action-result",
                json!({"id":"action","request":request,"status":"FAILED","detail":"keys unavailable"}),
            ),
        ] {
            responses.push(custody_post(&client, &event, path, &body).await);
        }
        responses.push(
            post_with(
                &client,
                runner_header(&event),
                "/trustee/register-keys",
                &json!({"signing_public_key":"signing","share_encryption_public_key":"encryption","keys_custody":"HSM_SEALED"}),
            )
            .await,
        );
        for (status, body) in responses {
            assert_eq!(status, Status::InternalServerError);
            assert_eq!(
                body["message"],
                "The trustee update service is unavailable"
            );
        }
    }
}
