// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::database::try_get_queue_pool;
use anyhow::{anyhow, Context, Result};
use celery::prelude::Task;
use celery::Celery;
use pgmq_broker::PgmqBrokerBuilder;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;
use strum::IntoEnumIterator;
use strum_macros::{AsRefStr, EnumIter, EnumString, IntoStaticStr};
use tokio::sync::OnceCell;
use tracing::{event, instrument, Level};

use crate::services::messaging::checks::check_messaging_accounts;
use crate::services::plugins_manager::plugin_manager::init_plugin_manager;
use crate::tasks::activity_logs_report::generate_activity_logs_report;
use crate::tasks::apply_configuration_package::apply_configuration_package;
use crate::tasks::apply_reconciliation_patch::apply_reconciliation_patch;
use crate::tasks::audit_electoral_log::audit_electoral_log;
use crate::tasks::audit_log_outbox::post_audit_log_outbox;
use crate::tasks::backfill_ballot_verification_keys::backfill_ballot_verification_keys;
use crate::tasks::create_ballot_receipt::create_ballot_receipt;
use crate::tasks::create_keys::create_keys;
use crate::tasks::delete_election_event::delete_election_event_t;
use crate::tasks::delete_tenant::delete_tenant_t;
use crate::tasks::delete_users::delete_users;
use crate::tasks::edit_user::edit_user;
use crate::tasks::electoral_log::{
    electoral_log_batch_dispatcher, enqueue_electoral_log_event, process_electoral_log_events_batch,
};
use crate::tasks::enforce_signed_closes::enforce_signed_closes_task;
use crate::tasks::execute_tally_session::execute_tally_session;
use crate::tasks::export_application::export_application;
use crate::tasks::export_audit_logs::export_audit_logs;
use crate::tasks::export_ballot_publication::export_ballot_publication;
use crate::tasks::export_certificate_authority::export_certificate_authority;
use crate::tasks::export_election_event::export_election_event;
use crate::tasks::export_monitoring_data::export_monitoring_data;
use crate::tasks::export_tally_results::export_tally_results_to_xlsx_task;
use crate::tasks::export_tasks_execution::export_tasks_execution;
use crate::tasks::export_templates::export_templates;
use crate::tasks::export_tenant_config::export_tenant_config;
use crate::tasks::export_trustees::export_trustees_task;
use crate::tasks::export_users::export_users;
use crate::tasks::generate_reconciliation_patches::generate_reconciliation_patches;
use crate::tasks::generate_report::generate_report;
use crate::tasks::generate_template::generate_template;
use crate::tasks::import_application::import_applications;
use crate::tasks::import_election_event::import_election_event;
use crate::tasks::import_templates::import_templates_task;
use crate::tasks::import_tenant_config::import_tenant_config;
use crate::tasks::import_users::import_users;
use crate::tasks::insert_election_event::insert_election_event_t;
use crate::tasks::insert_tenant::insert_tenant;
use crate::tasks::manage_election_allow_tally::manage_election_allow_tally;
use crate::tasks::manage_election_dates::manage_election_date;
use crate::tasks::manage_election_event_date::manage_election_event_date;
use crate::tasks::manage_election_event_enrollment::manage_election_event_enrollment;
use crate::tasks::manage_election_event_lockdown::manage_election_event_lockdown;
use crate::tasks::manage_election_init_report::manage_election_init_report;
use crate::tasks::manage_election_lifecycle_window::manage_election_lifecycle_window;
use crate::tasks::manage_election_voting_period_end::manage_election_voting_period_end;
use crate::tasks::manage_electoral_log_dead_letters::manage_electoral_log_dead_letters;
use crate::tasks::manual_verification_report::generate_manual_verification_report;
use crate::tasks::migrate_messaging_attributes::migrate_messaging_attributes;
use crate::tasks::migrate_realm_permissions::migrate_realm_permissions;
use crate::tasks::migrate_registration_flows::migrate_registration_flows;
use crate::tasks::migrate_tenant_logs::migrate_tenant_logs;
use crate::tasks::migrate_vote_privacy_realms::migrate_vote_privacy_realms;
use crate::tasks::miru_plugin_tasks::create_transmission_package_task;
use crate::tasks::miru_plugin_tasks::send_transmission_package_task;
use crate::tasks::plugins_tasks::execute_plugin_task;
use crate::tasks::post_tally::post_tally_task;
use crate::tasks::prepare_publication_preview::prepare_publication_preview;
use crate::tasks::process_board::process_board;
use crate::tasks::process_cast_vote::process_cast_vote;
use crate::tasks::publish_electoral_log_checkpoint::{
    publish_electoral_log_checkpoint, publish_periodic_electoral_log_checkpoints,
};
use crate::tasks::publish_results_website::publish_results_website_task;
use crate::tasks::purge_queue_archives::purge_queue_archives;
use crate::tasks::purge_staged_credentials::purge_staged_credentials;
use crate::tasks::purge_vote_privacy::purge_vote_privacy;
use crate::tasks::recompute_schedule_instants::recompute_schedule_instants;
use crate::tasks::reconcile_messages::reconcile_messages;
use crate::tasks::record_tenant_starting_points::record_tenant_starting_points;
use crate::tasks::recount_messaging_voters::{
    recount_messaging_voters, recount_messaging_voters_due,
};
use crate::tasks::refresh_monitoring_snapshot::{
    refresh_monitoring_event_snapshot, refresh_monitoring_snapshots,
};
use crate::tasks::refresh_staff_crls::refresh_staff_crls;
use crate::tasks::render_document_pdf::render_document_pdf;
use crate::tasks::render_report::render_report;
use crate::tasks::reset_tenant::reset_tenant_t;
use crate::tasks::review_boards::review_boards;
use crate::tasks::review_cast_votes::review_cast_votes;
use crate::tasks::run_signed_action::run_signed_action;
use crate::tasks::scheduled_events::scheduled_events;
use crate::tasks::scheduled_reports::scheduled_reports;
use crate::tasks::seal_ballot_boxes::{
    schedule_ballot_box_seals, seal_ballot_box, seal_ballot_boxes,
};
use crate::tasks::send_template::send_template;
use crate::tasks::sequence_ballot_box::{schedule_ballot_box_sequencers, sequence_ballot_box};
use crate::tasks::set_public_key::set_public_key;
use crate::tasks::signing_log_outbox::post_signing_log_outbox;
use crate::tasks::signing_requests::{expire_signing_requests, sweep_signing_executions};
use crate::tasks::update_election_event_ballot_styles::update_election_event_ballot_styles;
use crate::tasks::voter_information_letter::generate_voter_information_letter;

/// The environment's task queues. Each environment has its own task-queue database, so
/// queue names are the same in every environment.
#[derive(AsRefStr, Clone, Copy, Debug, EnumIter, EnumString, Eq, IntoStaticStr, PartialEq)]
pub enum Queue {
    #[strum(serialize = "beat")]
    Beat,
    #[strum(serialize = "short_queue")]
    Short,
    #[strum(serialize = "communication_queue")]
    Communication,
    #[strum(serialize = "tally_queue")]
    Tally,
    #[strum(serialize = "reports_queue")]
    Reports,
    #[strum(serialize = "import_export_queue")]
    ImportExport,
    #[strum(serialize = "electoral_log_beat_queue")]
    ElectoralLogBeat,
    #[strum(serialize = "electoral_log_batch_queue")]
    ElectoralLogBatch,
    #[strum(serialize = "electoral_log_event_queue")]
    ElectoralLogEvent,
    #[strum(serialize = "electoral_log_dead_letter_queue")]
    ElectoralLogDeadLetter,
    /// The monitoring snapshot passes: long, CPU-bound counts that must not
    /// hold up the reports voters wait for.
    #[strum(serialize = "monitoring_queue")]
    Monitoring,
}

impl Queue {
    pub fn queue_name(&self) -> &'static str {
        self.into()
    }

    /// Every queue, as the task-queue database setup creates them.
    pub fn all_names() -> Vec<&'static str> {
        Queue::iter().map(|queue| queue.queue_name()).collect()
    }
}

/// The main struct for global Celery configuration.
/// Set at-most once; either by command line options during startup or falls back to defaults.
pub struct CeleryConfig {
    pub prefetch_count: u16,
    pub acks_late: bool,
    pub task_max_retries: u32,
    pub broker_connection_max_retries: u32,
    pub heartbeat_secs: u16,
}

/// Global Celery configuration.
/// Expected to be either set once during startup or used with defaults.
static CELERY_CONFIG: LazyLock<RwLock<CeleryConfig>> = LazyLock::new(|| {
    RwLock::new(CeleryConfig {
        prefetch_count: 100,
        acks_late: true,
        task_max_retries: 4,
        broker_connection_max_retries: 5,
        heartbeat_secs: 10,
    })
});

/// Global Celery queues configured.
/// Expected to be either set once during startup or kept empty.
static QUEUES: LazyLock<RwLock<Vec<String>>> = LazyLock::new(|| RwLock::new(Vec::new()));

/// Globally configured worker threads.
static WORKER_THREADS: LazyLock<RwLock<usize>> = LazyLock::new(|| RwLock::new(1));

/// Global app execution status.
static IS_APP_ACTIVE: LazyLock<RwLock<bool>> = LazyLock::new(|| RwLock::new(true));

/// Update global Celery config.
/// Expected to be called at-most once, during startup.
pub fn set_config(new_config: CeleryConfig) {
    let mut config = CELERY_CONFIG
        .write()
        .expect("failed to write-lock CeleryConfig");
    *config = new_config;
}

/// Update global Celery queues.
/// Expected to be called at-most once, during startup.
pub fn set_queues(new_queues: Vec<String>) {
    *QUEUES.write().expect("failed to write-lock queues") = new_queues;
}

/// Get globally configured Celery queues.
pub fn get_queues() -> Vec<String> {
    QUEUES.read().expect("failed to read-lock queues").clone()
}

/// Update global worker threads.
/// Expected to be called at-most once, during startup.
pub fn set_worker_threads(new_val: usize) {
    *WORKER_THREADS
        .write()
        .expect("failed to write-lock worker_threads") = new_val;
}

/// Get global worker threads.
pub fn get_worker_threads() -> usize {
    *WORKER_THREADS
        .read()
        .expect("failed to read-lock worker_threads")
}

/// Update global app execution status.
#[instrument]
pub fn set_is_app_active(new_val: bool) {
    *IS_APP_ACTIVE
        .write()
        .expect("failed to write-lock is_app_active") = new_val;
}

/// Get global app execution status.
pub fn get_is_app_active() -> bool {
    *IS_APP_ACTIVE
        .read()
        .expect("failed to read-lock is_app_active")
}

/// CELERY_APP holds the high-level Celery application. Note: The Celery app is
/// built separately from the Broker because it handles task routing/scheduling.
static CELERY_APP: OnceCell<Arc<Celery>> = OnceCell::const_new();

/// How long a producer inside a request waits for the Celery app to be built.
const REQUEST_CELERY_APP_TIMEOUT: Duration = Duration::from_secs(5);

/// Returns the global Celery app.
#[instrument]
pub async fn get_celery_app() -> Arc<Celery> {
    init_celery_app().await.unwrap_or_else(|err| {
        tracing::error!("{:#}", err);
        panic!("{:#}", err);
    })
}

/// Builds the global Celery app, or returns the error that kept it from being built; a later
/// call tries again.
#[instrument]
pub async fn init_celery_app() -> Result<Arc<Celery>> {
    CELERY_APP
        .get_or_try_init(generate_celery_app)
        .await
        .cloned()
}

/// The global Celery app for producers inside requests, such as a voter's: an unreachable
/// task-queue database fails their enqueue within seconds instead of failing the request.
#[instrument]
pub async fn try_get_celery_app() -> Result<Arc<Celery>> {
    tokio::time::timeout(REQUEST_CELERY_APP_TIMEOUT, init_celery_app())
        .await
        .map_err(|_| anyhow!("Timed out connecting to the task-queue database"))?
}

#[instrument]
pub async fn generate_celery_app() -> Result<Arc<Celery>> {
    let CeleryConfig {
        prefetch_count,
        acks_late,
        task_max_retries,
        broker_connection_max_retries,
        heartbeat_secs,
    } = *CELERY_CONFIG
        .read()
        .map_err(|_| anyhow!("failed to read-lock CeleryConfig"))?;

    event!(
        Level::INFO,
        "prefetch_count: {}, acks_late: {}",
        prefetch_count,
        acks_late
    );
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;

    if !acks_late {
        return Err(anyhow!(
            "PGMQ requires late acknowledgement for recoverable task execution"
        ));
    }
    init_plugin_manager().await?;
    let queue_pool = try_get_queue_pool().await?;

    celery::app!(
        broker_builder = Box::new(
            PgmqBrokerBuilder::from_pool(queue_pool).environment(&slug)
        ),
        tasks = [
            apply_configuration_package,
            create_keys,
            review_boards,
            reconcile_messages,
            check_messaging_accounts,
            recount_messaging_voters,
            recount_messaging_voters_due,
            process_board,
            render_report,
            generate_report,
            generate_template,
            create_ballot_receipt,
            set_public_key,
            execute_tally_session,
            update_election_event_ballot_styles,
            insert_election_event_t,
            insert_tenant,
            send_template,
            import_users,
            export_users,
            import_election_event,
            scheduled_events,
            manage_election_event_date,
            manage_election_event_enrollment,
            manage_election_event_lockdown,
            manage_election_init_report,
            manage_election_voting_period_end,
            generate_manual_verification_report,
            manage_election_allow_tally,
            manage_election_date,
            export_election_event,
            generate_activity_logs_report,
            audit_electoral_log,
            publish_electoral_log_checkpoint,
            publish_periodic_electoral_log_checkpoints,
            purge_queue_archives,
            purge_staged_credentials,
            manage_electoral_log_dead_letters,
            export_certificate_authority,
            create_transmission_package_task,
            send_transmission_package_task,
            delete_election_event_t,
            delete_tenant_t,
            reset_tenant_t,
            delete_users,
            export_tasks_execution,
            scheduled_reports,
            review_cast_votes,
            schedule_ballot_box_sequencers,
            sequence_ballot_box,
            export_templates,
            export_ballot_publication,
            export_application,
            import_applications,
            export_trustees_task,
            export_tenant_config,
            export_audit_logs,
            import_tenant_config,
            enqueue_electoral_log_event,
            process_electoral_log_events_batch,
            electoral_log_batch_dispatcher,
            refresh_monitoring_snapshots,
            refresh_monitoring_event_snapshot,
            export_monitoring_data,
            process_cast_vote,
            edit_user,
            render_document_pdf,
            execute_plugin_task,
            prepare_publication_preview,
            export_tally_results_to_xlsx_task,
            post_tally_task,
            import_templates_task,
            publish_results_website_task,
            generate_reconciliation_patches,
            apply_reconciliation_patch,
            generate_voter_information_letter,
            migrate_realm_permissions,
            purge_vote_privacy,
            backfill_ballot_verification_keys,
            post_signing_log_outbox,
            post_audit_log_outbox,
            migrate_tenant_logs,
            record_tenant_starting_points,
            migrate_vote_privacy_realms,
            expire_signing_requests,
            sweep_signing_executions,
            refresh_staff_crls,
            migrate_registration_flows,
            migrate_messaging_attributes,
            run_signed_action,
            manage_election_lifecycle_window,
            enforce_signed_closes_task,
            recompute_schedule_instants,
            seal_ballot_boxes,
            seal_ballot_box,
            schedule_ballot_box_seals,
        ],
        task_routes = [
            create_keys::NAME => Queue::Short.queue_name(),
            review_boards::NAME => Queue::Beat.queue_name(),
            // The messaging sweep must not wait behind bulk sends.
            reconcile_messages::NAME => Queue::Beat.queue_name(),
            // The daily account check: a few provider requests per account.
            check_messaging_accounts::NAME => Queue::Beat.queue_name(),
            // Voter recounts: long counts on the Keycloak database, kept off
            // the sweep's queue; beat's pass only asks for them.
            recount_messaging_voters::NAME => Queue::Monitoring.queue_name(),
            recount_messaging_voters_due::NAME => Queue::Beat.queue_name(),
            process_board::NAME => Queue::Beat.queue_name(),
            render_report::NAME => Queue::Reports.queue_name(),
            create_ballot_receipt::NAME => Queue::Reports.queue_name(),
            generate_report::NAME => Queue::Reports.queue_name(),
            generate_template::NAME => Queue::Reports.queue_name(),
            render_document_pdf::NAME => Queue::Reports.queue_name(),
            set_public_key::NAME => Queue::Short.queue_name(),
            execute_tally_session::NAME => Queue::Tally.queue_name(),
            update_election_event_ballot_styles::NAME => Queue::Short.queue_name(),
            insert_election_event_t::NAME => Queue::Short.queue_name(),
            insert_tenant::NAME => Queue::Short.queue_name(),
            send_template::NAME => Queue::Communication.queue_name(),
            import_users::NAME => Queue::ImportExport.queue_name(),
            export_users::NAME => Queue::ImportExport.queue_name(),
            export_election_event::NAME => Queue::ImportExport.queue_name(),
            audit_electoral_log::NAME => Queue::Reports.queue_name(),
            publish_electoral_log_checkpoint::NAME => Queue::Short.queue_name(),
            publish_periodic_electoral_log_checkpoints::NAME => Queue::Beat.queue_name(),
            purge_queue_archives::NAME => Queue::Beat.queue_name(),
            purge_staged_credentials::NAME => Queue::Beat.queue_name(),
            manage_electoral_log_dead_letters::NAME => Queue::Short.queue_name(),
            generate_activity_logs_report::NAME => Queue::Reports.queue_name(), // Using reports queue because there is more memory allocated for that queue
            export_tasks_execution::NAME => Queue::ImportExport.queue_name(),
            export_trustees_task::NAME => Queue::ImportExport.queue_name(),
            import_election_event::NAME => Queue::ImportExport.queue_name(),
            export_templates::NAME => Queue::ImportExport.queue_name(),
            export_tenant_config::NAME => Queue::ImportExport.queue_name(),
            export_audit_logs::NAME => Queue::ImportExport.queue_name(),
            import_tenant_config::NAME => Queue::ImportExport.queue_name(),
            apply_configuration_package::NAME => Queue::ImportExport.queue_name(),
            scheduled_events::NAME => Queue::Beat.queue_name(),
            scheduled_reports::NAME => Queue::Beat.queue_name(),
            review_cast_votes::NAME => Queue::Beat.queue_name(),
            schedule_ballot_box_sequencers::NAME => Queue::ElectoralLogBeat.queue_name(),
            sequence_ballot_box::NAME => Queue::ElectoralLogBatch.queue_name(),
            manage_election_date::NAME => Queue::Beat.queue_name(),
            manage_election_event_date::NAME => Queue::Beat.queue_name(),
            manage_election_event_enrollment::NAME => Queue::Beat.queue_name(),
            manage_election_event_lockdown::NAME => Queue::Beat.queue_name(),
            manage_election_init_report::NAME => Queue::Beat.queue_name(),
            manage_election_voting_period_end::NAME => Queue::Beat.queue_name(),
            generate_manual_verification_report::NAME => Queue::Reports.queue_name(),
            manage_election_allow_tally::NAME => Queue::Beat.queue_name(),
            create_transmission_package_task::NAME => Queue::Short.queue_name(),
            send_transmission_package_task::NAME => Queue::Short.queue_name(),
            delete_election_event_t::NAME => Queue::Short.queue_name(),
            delete_tenant_t::NAME => Queue::Short.queue_name(),
            reset_tenant_t::NAME => Queue::Short.queue_name(),
            // Same queue as import_users/export_users: same order of
            // magnitude of work over the same voter set.
            delete_users::NAME => Queue::ImportExport.queue_name(),
            export_ballot_publication::NAME => Queue::ImportExport.queue_name(),
            export_application::NAME => Queue::ImportExport.queue_name(),
            import_applications::NAME => Queue::ImportExport.queue_name(),
            enqueue_electoral_log_event::NAME => Queue::ElectoralLogEvent.queue_name(),
            process_electoral_log_events_batch::NAME => Queue::ElectoralLogBatch.queue_name(),
            electoral_log_batch_dispatcher::NAME => Queue::ElectoralLogBeat.queue_name(),
            refresh_monitoring_snapshots::NAME => Queue::Beat.queue_name(),
            refresh_monitoring_event_snapshot::NAME => Queue::Monitoring.queue_name(),
            export_monitoring_data::NAME => Queue::Reports.queue_name(),
            execute_plugin_task::NAME => Queue::Short.queue_name(),
            prepare_publication_preview::NAME => Queue::Beat.queue_name(),
            export_tally_results_to_xlsx_task::NAME => Queue::ImportExport.queue_name(),
            post_tally_task::NAME => Queue::Reports.queue_name(),
            import_templates_task::NAME => Queue::ImportExport.queue_name(),
            export_certificate_authority::NAME => Queue::ImportExport.queue_name(),
            publish_results_website_task::NAME => Queue::Reports.queue_name(),
            process_cast_vote::NAME => Queue::Communication.queue_name(),
            edit_user::NAME => Queue::Short.queue_name(),
            // Same queue as import_users/export_users: same order of
            // magnitude of work.
            generate_reconciliation_patches::NAME => Queue::ImportExport.queue_name(),
            apply_reconciliation_patch::NAME => Queue::ImportExport.queue_name(),
            generate_voter_information_letter::NAME => Queue::Reports.queue_name(),
            migrate_realm_permissions::NAME => Queue::Short.queue_name(),
            purge_vote_privacy::NAME => Queue::Short.queue_name(),
            backfill_ballot_verification_keys::NAME => Queue::Short.queue_name(),
            migrate_registration_flows::NAME => Queue::Short.queue_name(),
            migrate_messaging_attributes::NAME => Queue::Short.queue_name(),
            post_signing_log_outbox::NAME => Queue::ElectoralLogBeat.queue_name(),
            post_audit_log_outbox::NAME => Queue::ElectoralLogBeat.queue_name(),
            migrate_tenant_logs::NAME => Queue::Short.queue_name(),
            record_tenant_starting_points::NAME => Queue::Short.queue_name(),
            migrate_vote_privacy_realms::NAME => Queue::Short.queue_name(),
            expire_signing_requests::NAME => Queue::Beat.queue_name(),
            sweep_signing_executions::NAME => Queue::Beat.queue_name(),
            refresh_staff_crls::NAME => Queue::Beat.queue_name(),
            run_signed_action::NAME => Queue::Short.queue_name(),
            manage_election_lifecycle_window::NAME => Queue::Beat.queue_name(),
            enforce_signed_closes_task::NAME => Queue::Beat.queue_name(),
            recompute_schedule_instants::NAME => Queue::Beat.queue_name(),
            // The dispatcher and the close's schedule are light. Sealing a
            // box goes on the short queue: every worker configuration
            // consumes it and long tallies (tally queue) don't hold it.
            seal_ballot_boxes::NAME => Queue::Beat.queue_name(),
            schedule_ballot_box_seals::NAME => Queue::Beat.queue_name(),
            seal_ballot_box::NAME => Queue::Short.queue_name(),
        ],
        default_queue = Queue::Short.queue_name(),
        prefetch_count = prefetch_count,
        acks_late = acks_late,
        task_max_retries = task_max_retries,
        heartbeat = Some(heartbeat_secs),
        broker_connection_max_retries = broker_connection_max_retries,
    )
    .await
    .map_err(|err| anyhow!("{:?}", err))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    /// `task::NAME => Queue::X` pairs of a `task_routes = [...]` list.
    fn routes(source: &str) -> BTreeMap<String, String> {
        let start = source.find("task_routes = [").expect("a task_routes list");
        let list = &source[start..];
        let end = list.find("\n        ],").expect("the end of the list");
        list[..end]
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                let (task, queue) = line.split_once("::NAME => Queue::")?;
                let queue = queue.split('.').next()?;
                Some((task.to_string(), queue.to_string()))
            })
            .collect()
    }

    /// Beat routes the tasks it schedules itself, and the workers route
    /// every task: both must send a task to the same queue.
    #[test]
    fn beat_and_worker_routes_agree() {
        let worker = routes(include_str!("celery_app.rs"));
        let beat = routes(include_str!("../bin/beat.rs"));
        assert!(beat.len() > 5, "{beat:?}");
        for (task, queue) in &beat {
            assert_eq!(
                worker.get(task),
                Some(queue),
                "{task} goes to {queue} from beat but not from the workers"
            );
        }
        assert_eq!(
            worker.get("reconcile_messages").map(String::as_str),
            Some("Beat")
        );
        for routes in [&worker, &beat] {
            assert_eq!(
                routes.get("check_messaging_accounts").map(String::as_str),
                Some("Beat")
            );
        }
    }
}
