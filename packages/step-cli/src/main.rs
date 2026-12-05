// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
// //
// // SPDX-License-Identifier: AGPL-3.0-only

mod acceptance;
mod adapters;
mod commands;
mod domain;
mod load;
mod ports;
mod tests;
mod types;
mod utils;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "cli",
    version = "1.0",
    about = "CLI tool for managing Sequent tasks"
)]
struct Cli {
    #[command(subcommand)]
    command: MainCommand,
}

#[derive(Subcommand)]
enum MainCommand {
    /// Check an acceptance stage against a live election event and keep its evidence.
    #[command(subcommand)]
    Acceptance(acceptance::Command),
    /// Prepare and measure complete synthetic voting journeys.
    #[command(subcommand)]
    Load(load::Command),
    #[command(subcommand)]
    Step(StepCommands),
}

#[derive(Subcommand)]
enum StepCommands {
    BuildElectionEvent(commands::build_election_event::BuildElectionEvent),
    CompilePlan(commands::compile_plan::CompilePlan),
    Config(commands::configure::Config),
    AuditElectoralLog(commands::audit_electoral_log::AuditElectoralLogCLI),
    CreateTenant(commands::create_tenant::CreateTenant),
    CreateElectionEvent(commands::create_election_event::CreateElectionEventCLI),
    CreateElection(commands::create_election::CreateElection),
    CreateContest(commands::create_contest::CreateContest),
    CreateCandidate(commands::create_candidate::CreateCandidate),
    CreateArea(commands::create_area::CreateArea),
    CreateAreaContest(commands::create_area_contest::CreateAreaContest),
    CreateVoter(commands::create_voter::CreateVoter),
    DeleteElectionEvent(commands::delete_election_event::DeleteElectionEventCLI),
    DeleteTenant(commands::delete_tenant::DeleteTenantCLI),
    EmbedImage(commands::embed_image::EmbedImage),
    ExportCastVotes(commands::export_cast_votes::ExportCastVotes),
    ExportElectionEvent(commands::export_election_event::ExportElectionEventCommand),
    UpdateVoter(commands::update_voter::UpdateVoter),
    ImportElection(commands::import_election_event::ImportElectionEventFile),
    ImportVoters(commands::import_voters::ImportVoters),
    Publish(commands::publish_changes::PublishChanges),
    RefreshToken(commands::refresh_token::Refresh),
    StartKeyCeremony(commands::start_key_ceremony::StartKeyCeremony),
    CompleteKeyCeremony(commands::complete_key_ceremony::Complete),
    GetKeyCeremonyStatus(commands::get_key_ceremony_status::GetKeyCeremonyStatus),
    StartTally(commands::start_tally::StartTallyCeremony),
    SignRequest(commands::sign_request::SignRequest),
    UpdateTally(commands::update_tally_status::UpdateTallyStatus),
    SubmitTallyResolution(commands::submit_tally_resolution::SubmitTallyResolution),
    TallySheet(commands::tally_sheet::TallySheetCommand),
    ConfirmKeyTally(commands::authorize_tally_custody::AuthorizeTallyCustodyCommand),
    RenderTemplate(commands::render_template::RenderTemplate),
    GenerateVoters(commands::generate_voters::GenerateVoters),
    DuplicateVotes(commands::duplicate_votes::DuplicateVotes),
    CreateApplications(commands::create_applications::CreateApplications),
    CreateElectoralLogs(commands::create_electoral_logs::CreateElectoralLogs),
    HashPassword(commands::hash_passwords::HashPasswords),
    UpdateEventVotingStatus(commands::update_event_voting_status::UpdateElectionEventVotingStatus),
    UpdateElectionVotingStatus(
        commands::update_election_voting_status::UpdateElectionVotingStatusCommand,
    ),
    DownloadTallyResults(commands::download_tally_results::DownloadTallyResults),
    GeneratePreviewUrl(commands::generate_preview::GeneratePreview),
    ConfigureResultsWebsite(commands::results_publication::ConfigureResultsWebsite),
    PublishResults(commands::results_publication::PublishResults),
    RevokeResultsPublication(commands::results_publication::RevokeResultsPublication),
    ExportTenantConfig(commands::export_tenant_config::ExportTenantConfig),
    ImportTenantConfig(commands::import_tenant_config::ImportTenantConfig),
    ApplyConfigurationPackage(commands::apply_configuration_package::ApplyConfigurationPackage),
    ListTrustees(commands::get_trustees::ListTrustees),
    CreateTrustee(commands::create_trustee::CreateTrustee),
    DownloadDocument(commands::download_document::DownloadDocument),
    UploadDocument(commands::upload_document::UploadDocument),
    MigrateRealmPermissions(commands::migrate_realm_permissions::MigrateRealmPermissions),
    MigrateRegistrationFlows(commands::migrate_registration_flows::MigrateRegistrationFlows),
    VerifyBallotBoxSeal(commands::verify_ballot_box_seal::VerifyBallotBoxSeal),
    VerifyBallotDatabaseSeal(commands::verify_ballot_database_seal::VerifyBallotDatabaseSeal),
    VerifyPackage(commands::verify_package::VerifyPackage),
    ReadinessCheck(commands::readiness_check::ReadinessCheck),
    ResolveVoterPseudonym(commands::resolve_voter_pseudonym::ResolveVoterPseudonym),
    VerifyTransmissionPackage(commands::verify_transmission_package::VerifyTransmissionPackage),
}

fn main() {
    let cli = Cli::parse();

    match &cli.command {
        MainCommand::Acceptance(command) => {
            if let Err(error) = command.run() {
                eprintln!("{error:#}");
                std::process::exit(1);
            }
        }
        MainCommand::Load(command) => {
            if let Err(error) = command.run() {
                eprintln!("{error:#}");
                std::process::exit(1);
            }
        }
        MainCommand::Step(step_cmd) => match step_cmd {
            StepCommands::BuildElectionEvent(cmd) => cmd.run(),
            StepCommands::EmbedImage(cmd) => cmd.run(),
            StepCommands::CompilePlan(cmd) => cmd.run(),
            StepCommands::Config(cmd) => cmd.run(),
            StepCommands::AuditElectoralLog(audit) => exit_on_error(audit.run()),
            StepCommands::CreateTenant(create_tenant) => exit_on_error(create_tenant.run()),
            StepCommands::CreateElectionEvent(create_event) => create_event.run(),
            StepCommands::CreateElection(create_election) => create_election.run(),
            StepCommands::CreateContest(create_contest) => create_contest.run(),
            StepCommands::CreateCandidate(create_candidate) => create_candidate.run(),
            StepCommands::CreateArea(create_area) => create_area.run(),
            StepCommands::CreateAreaContest(create_area_contest) => create_area_contest.run(),
            StepCommands::ExportCastVotes(export_cast_votes) => {
                exit_on_error(export_cast_votes.run())
            }
            StepCommands::ExportElectionEvent(export_election_event) => export_election_event.run(),
            StepCommands::ImportElection(import) => import.run(),
            StepCommands::ImportVoters(import_voters) => exit_on_error(import_voters.run()),
            StepCommands::CreateVoter(create_voter) => create_voter.run(),
            StepCommands::DeleteElectionEvent(delete_event) => exit_on_error(delete_event.run()),
            StepCommands::DeleteTenant(delete_tenant) => exit_on_error(delete_tenant.run()),
            StepCommands::UpdateVoter(update_voter) => update_voter.run(),
            StepCommands::Publish(publish_ballot) => publish_ballot.run(),
            StepCommands::RefreshToken(refresh) => refresh.run(),
            StepCommands::StartKeyCeremony(start) => start.run(),
            StepCommands::CompleteKeyCeremony(complete) => complete.run(),
            StepCommands::GetKeyCeremonyStatus(status) => exit_on_error(status.run()),
            StepCommands::StartTally(start) => start.run(),
            StepCommands::SignRequest(sign) => {
                exit_on_error(sign.run().map_err(|error| format!("{error:#}")))
            }
            StepCommands::UpdateTally(update) => update.run(),
            StepCommands::SubmitTallyResolution(submit) => submit.run(),
            StepCommands::TallySheet(command) => command.run(),
            StepCommands::ConfirmKeyTally(confirm) => confirm.run(),
            StepCommands::RenderTemplate(render) => render.run(),
            StepCommands::GenerateVoters(render) => render.run(),
            StepCommands::DuplicateVotes(render) => render.run(),
            StepCommands::CreateApplications(render) => render.run(),
            StepCommands::CreateElectoralLogs(render) => render.run(),
            StepCommands::HashPassword(command) => {
                if let Err(error) = command.run() {
                    eprintln!("Error! Failed to generate hashed passwords: {error:#}");
                    std::process::exit(1);
                }
            }
            StepCommands::UpdateEventVotingStatus(update_event_voting_status) => {
                update_event_voting_status.run()
            }
            StepCommands::UpdateElectionVotingStatus(update_election_voting_status) => {
                update_election_voting_status.run()
            }
            StepCommands::DownloadTallyResults(download) => download.run(),
            StepCommands::GeneratePreviewUrl(render) => render.run(),
            StepCommands::ConfigureResultsWebsite(configure_results_website) => {
                configure_results_website.run()
            }
            StepCommands::PublishResults(publish_results) => publish_results.run(),
            StepCommands::RevokeResultsPublication(revoke_results_publication) => {
                revoke_results_publication.run()
            }
            StepCommands::ExportTenantConfig(export) => exit_on_error(export.run()),
            StepCommands::ImportTenantConfig(import) => exit_on_error(import.run()),
            StepCommands::ApplyConfigurationPackage(apply) => exit_on_error(apply.run()),
            StepCommands::ListTrustees(list) => exit_on_error(list.run()),
            StepCommands::CreateTrustee(create) => exit_on_error(create.run()),
            StepCommands::DownloadDocument(download) => exit_on_error(download.run()),
            StepCommands::UploadDocument(upload) => exit_on_error(upload.run()),
            StepCommands::MigrateRealmPermissions(migrate) => {
                exit_on_error(migrate.run().map_err(|error| format!("{error:#}")))
            }
            StepCommands::MigrateRegistrationFlows(migrate) => {
                exit_on_error(migrate.run().map_err(|error| format!("{error:#}")))
            }
            StepCommands::VerifyBallotBoxSeal(verify) => {
                exit_on_error(verify.run().map_err(|error| format!("{error:#}")))
            }
            StepCommands::VerifyBallotDatabaseSeal(verify) => {
                exit_on_error(verify.run().map_err(|error| format!("{error:#}")))
            }
            StepCommands::VerifyPackage(cmd) => cmd.run(),
            StepCommands::ReadinessCheck(cmd) => exit_on_error(cmd.run()),
            StepCommands::ResolveVoterPseudonym(cmd) => exit_on_error(cmd.run()),
            StepCommands::VerifyTransmissionPackage(cmd) => cmd.run(),
        },
    }
}

/// Give scripts a nonzero status while leaving the detailed error on stderr.
fn exit_on_error(result: Result<(), impl std::fmt::Display>) {
    if let Err(error) = result {
        eprintln!("Error! {error:#}");
        std::process::exit(1);
    }
}
