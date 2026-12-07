// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::domain::keys_ceremony::{KeygenAuditEntry, KeysBoardStep, NewKeysCeremony};
use crate::ports::keys_ceremony::{
    KeysCeremonies, KeysCeremonyAudit, KeysCeremonyElectionEvents, KeysCeremonyElections,
    KeysCeremonyTasks, KeysCeremonyTrustees,
};
use crate::postgres::trustee::{TrusteeRunnerBinding, TrusteeRunnerIdentity};
use anyhow::{anyhow, Result};
use sequent_core::types::ceremonies::Log;
use sequent_core::types::hasura::core::{Election, ElectionEvent, KeysCeremony, Trustee};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

/// A store call that a test can make fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StoreCall {
    TrusteesByName,
    KeysCeremonies,
    InsertKeysCeremony,
    UpdateKeysCeremonyStatus,
    ElectionPermissionLabels,
}

/// A status update the store received.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusUpdate {
    pub keys_ceremony_id: String,
    pub status: Value,
    pub execution_status: String,
    /// Whether the ceremony had been locked before the update.
    pub locked: bool,
}

#[derive(Default)]
pub struct KeysCeremonyTables {
    pub keys_ceremonies: Vec<KeysCeremony>,
    pub trustees: Vec<Trustee>,
    /// What the trustees' runners registered.
    pub runner_bindings: Vec<TrusteeRunnerBinding>,
    /// The trustees runners manage.
    pub runner_identities: Vec<TrusteeRunnerIdentity>,
    /// The tenants being reset.
    pub resetting: HashSet<String>,
    /// The store calls about trustees, in order, to check that the reset
    /// fence comes first.
    pub trustee_calls: Vec<&'static str>,
    pub elections: Vec<Election>,
    pub election_events: Vec<ElectionEvent>,
    pub status_updates: Vec<StatusUpdate>,
    pub native_configurations: Vec<(String, String, String, Vec<u8>)>,
    pub locked: HashSet<String>,
    pub failing: HashSet<StoreCall>,
    /// The tenants whose trustee registrations were locked, in order.
    pub registration_locks: Vec<String>,
    /// For each read of trustees by name, whether the tenant's trustee
    /// registrations were locked then.
    pub trustee_reads_locked: Vec<bool>,
}

/// The keys ceremony tables. There is no transaction: what a use case wrote
/// stays even if it fails afterwards.
#[derive(Default)]
pub struct MemoryKeysCeremonyStore(Mutex<KeysCeremonyTables>);

impl MemoryKeysCeremonyStore {
    pub fn tables(&self) -> MutexGuard<'_, KeysCeremonyTables> {
        self.0.lock().expect("keys ceremony tables lock")
    }

    pub fn fail(&self, call: StoreCall) {
        self.tables().failing.insert(call);
    }

    fn tables_for(&self, call: StoreCall) -> Result<MutexGuard<'_, KeysCeremonyTables>> {
        let tables = self.tables();
        if tables.failing.contains(&call) {
            return Err(anyhow!("{call:?} failed"));
        }
        Ok(tables)
    }
}

fn find_keys_ceremony(
    tables: &KeysCeremonyTables,
    tenant_id: &str,
    election_event_id: &str,
    keys_ceremony_id: &str,
) -> Result<KeysCeremony> {
    tables
        .keys_ceremonies
        .iter()
        .find(|keys_ceremony| {
            keys_ceremony.tenant_id == tenant_id
                && keys_ceremony.election_event_id == election_event_id
                && keys_ceremony.id == keys_ceremony_id
        })
        .cloned()
        .ok_or_else(|| anyhow!("Keys ceremony {keys_ceremony_id} not found"))
}

fn in_scope(
    election: &Election,
    tenant_id: &str,
    election_event_id: &str,
    election_id: Option<&str>,
) -> bool {
    election.tenant_id == tenant_id
        && election.election_event_id == election_event_id
        && election_id.is_none_or(|id| id == election.id)
}

impl KeysCeremonies for MemoryKeysCeremonyStore {
    async fn keys_ceremony(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        keys_ceremony_id: &str,
    ) -> Result<KeysCeremony> {
        find_keys_ceremony(
            &self.tables(),
            tenant_id,
            election_event_id,
            keys_ceremony_id,
        )
    }

    async fn lock_keys_ceremony(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        keys_ceremony_id: &str,
    ) -> Result<KeysCeremony> {
        let mut tables = self.tables();
        let keys_ceremony =
            find_keys_ceremony(&tables, tenant_id, election_event_id, keys_ceremony_id)?;
        tables.locked.insert(keys_ceremony.id.clone());
        Ok(keys_ceremony)
    }

    async fn keys_ceremonies(
        &self,
        tenant_id: &str,
        election_event_id: &str,
    ) -> Result<Vec<KeysCeremony>> {
        let tables = self.tables_for(StoreCall::KeysCeremonies)?;
        Ok(tables
            .keys_ceremonies
            .iter()
            .filter(|keys_ceremony| {
                keys_ceremony.tenant_id == tenant_id
                    && keys_ceremony.election_event_id == election_event_id
            })
            .cloned()
            .collect())
    }

    async fn insert_keys_ceremony(&self, ceremony: NewKeysCeremony) -> Result<()> {
        let mut tables = self.tables_for(StoreCall::InsertKeysCeremony)?;
        tables.keys_ceremonies.push(KeysCeremony {
            id: ceremony.id,
            created_at: None,
            last_updated_at: None,
            tenant_id: ceremony.tenant_id,
            election_event_id: ceremony.election_event_id,
            trustee_ids: ceremony.trustee_ids,
            status: Some(ceremony.status),
            execution_status: Some(ceremony.execution_status),
            labels: None,
            annotations: None,
            threshold: ceremony.threshold.into(),
            name: ceremony.name,
            settings: Some(ceremony.settings),
            is_default: Some(ceremony.is_default),
            permission_label: Some(ceremony.permission_labels),
        });
        Ok(())
    }

    async fn persist_dkg(
        &self,
        tenant_id: &str,
        event_id: &str,
        ceremony_id: &str,
        dkg: &protocol_board::DkgBoard,
        _manager: &protocol_board::BoardManager,
    ) -> Result<()> {
        self.tables().native_configurations.push((
            tenant_id.to_owned(),
            event_id.to_owned(),
            ceremony_id.to_owned(),
            dkg.configuration.to_bytes(),
        ));
        Ok(())
    }

    async fn update_keys_ceremony_status(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        keys_ceremony_id: &str,
        status: &Value,
        execution_status: &str,
    ) -> Result<()> {
        let mut guard = self.tables_for(StoreCall::UpdateKeysCeremonyStatus)?;
        let tables = &mut *guard;
        let keys_ceremony = tables
            .keys_ceremonies
            .iter_mut()
            .find(|keys_ceremony| {
                keys_ceremony.tenant_id == tenant_id
                    && keys_ceremony.election_event_id == election_event_id
                    && keys_ceremony.id == keys_ceremony_id
            })
            .ok_or_else(|| anyhow!("No keys ceremony found"))?;
        keys_ceremony.status = Some(status.clone());
        keys_ceremony.execution_status = Some(execution_status.to_string());
        tables.status_updates.push(StatusUpdate {
            keys_ceremony_id: keys_ceremony_id.to_string(),
            status: status.clone(),
            execution_status: execution_status.to_string(),
            locked: tables.locked.contains(keys_ceremony_id),
        });
        Ok(())
    }
}

impl KeysCeremonyTrustees for MemoryKeysCeremonyStore {
    async fn hold_against_reset(&self, tenant_id: &str) -> Result<bool> {
        let mut tables = self.tables();
        tables.trustee_calls.push("hold_against_reset");
        Ok(tables.resetting.contains(tenant_id))
    }

    async fn lock_trustee_registration_shared(&self, tenant_id: &str) -> Result<()> {
        let mut tables = self.tables();
        tables
            .trustee_calls
            .push("lock_trustee_registration_shared");
        tables.registration_locks.push(tenant_id.to_string());
        Ok(())
    }

    async fn runner_identities(&self, tenant_id: &str) -> Result<Vec<TrusteeRunnerIdentity>> {
        let mut tables = self.tables();
        tables.trustee_calls.push("runner_identities");
        Ok(tables
            .runner_identities
            .iter()
            .filter(|identity| identity.tenant_id == tenant_id)
            .cloned()
            .collect())
    }

    async fn trustees_by_name(&self, tenant_id: &str, names: &[String]) -> Result<Vec<Trustee>> {
        let mut tables = self.tables_for(StoreCall::TrusteesByName)?;
        tables.trustee_calls.push("trustees_by_name");
        let locked = tables
            .registration_locks
            .iter()
            .any(|locked| locked == tenant_id);
        tables.trustee_reads_locked.push(locked);
        Ok(tables
            .trustees
            .iter()
            .filter(|trustee| {
                trustee.tenant_id == tenant_id
                    && trustee
                        .name
                        .as_ref()
                        .is_some_and(|name| names.contains(name))
            })
            .cloned()
            .collect())
    }

    async fn trustees_by_id(&self, tenant_id: &str, ids: &[String]) -> Result<Vec<Trustee>> {
        Ok(self
            .tables()
            .trustees
            .iter()
            .filter(|trustee| trustee.tenant_id == tenant_id && ids.contains(&trustee.id))
            .cloned()
            .collect())
    }

    async fn runner_bindings(
        &self,
        tenant_id: &str,
        trustee_ids: &[String],
    ) -> Result<Vec<TrusteeRunnerBinding>> {
        // As the database does: by tenant and trustee id only, so that a
        // binding of another tenant is never read.
        let mut tables = self.tables();
        tables.trustee_calls.push("runner_bindings");
        Ok(tables
            .runner_bindings
            .iter()
            .filter(|binding| {
                binding.tenant_id == tenant_id && trustee_ids.contains(&binding.trustee_id)
            })
            .cloned()
            .collect())
    }

    async fn trustee_by_name(&self, tenant_id: &str, name: &str) -> Result<Trustee> {
        self.tables()
            .trustees
            .iter()
            .find(|trustee| trustee.tenant_id == tenant_id && trustee.name.as_deref() == Some(name))
            .cloned()
            .ok_or_else(|| anyhow!("Trustee {name} not found"))
    }
}

impl KeysCeremonyElections for MemoryKeysCeremonyStore {
    async fn election(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        election_id: &str,
    ) -> Result<Option<Election>> {
        Ok(self
            .tables()
            .elections
            .iter()
            .find(|election| in_scope(election, tenant_id, election_event_id, Some(election_id)))
            .cloned())
    }

    async fn assign_keys_ceremony(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        election_id: Option<String>,
        keys_ceremony_id: &str,
    ) -> Result<Vec<Election>> {
        let mut tables = self.tables();
        let assigned: Vec<Election> = tables
            .elections
            .iter_mut()
            .filter(|election| {
                in_scope(
                    election,
                    tenant_id,
                    election_event_id,
                    election_id.as_deref(),
                )
            })
            .map(|election| {
                election.keys_ceremony_id = Some(keys_ceremony_id.to_string());
                election.clone()
            })
            .collect();
        if assigned.is_empty() {
            return Err(anyhow!("No election found"));
        }
        Ok(assigned)
    }

    async fn first_election_of_keys_ceremony(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        keys_ceremony_id: &str,
    ) -> Result<Option<Election>> {
        Ok(self
            .tables()
            .elections
            .iter()
            .find(|election| {
                in_scope(election, tenant_id, election_event_id, None)
                    && election.keys_ceremony_id.as_deref() == Some(keys_ceremony_id)
            })
            .cloned())
    }

    async fn election_permission_labels(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        election_id: Option<String>,
    ) -> Result<Vec<String>> {
        let tables = self.tables_for(StoreCall::ElectionPermissionLabels)?;
        let elections: Vec<&Election> = tables
            .elections
            .iter()
            .filter(|election| {
                in_scope(
                    election,
                    tenant_id,
                    election_event_id,
                    election_id.as_deref(),
                )
            })
            .collect();
        if elections.is_empty() {
            return Err(anyhow!("No election found"));
        }
        Ok(elections
            .into_iter()
            .filter_map(|election| election.permission_label.clone())
            .collect())
    }
}

impl KeysCeremonyElectionEvents for MemoryKeysCeremonyStore {
    async fn election_event(
        &self,
        tenant_id: &str,
        election_event_id: &str,
    ) -> Result<ElectionEvent> {
        self.tables()
            .election_events
            .iter()
            .find(|election_event| {
                election_event.tenant_id == tenant_id && election_event.id == election_event_id
            })
            .cloned()
            .ok_or_else(|| anyhow!("Election event {election_event_id} not found"))
    }
}

#[derive(Default)]
pub struct MemoryKeysCeremonyAudit {
    entries: Mutex<Vec<KeygenAuditEntry>>,
    failing: Mutex<bool>,
}

impl MemoryKeysCeremonyAudit {
    pub fn entries(&self) -> Vec<KeygenAuditEntry> {
        self.entries.lock().expect("audit entries lock").clone()
    }

    pub fn fail(&self) {
        *self.failing.lock().expect("audit failure lock") = true;
    }
}

impl KeysCeremonyAudit for MemoryKeysCeremonyAudit {
    async fn keygen(&self, entry: KeygenAuditEntry) -> Result<()> {
        if *self.failing.lock().expect("audit failure lock") {
            return Err(anyhow!("keygen failed"));
        }
        self.entries.lock().expect("audit entries lock").push(entry);
        Ok(())
    }
}

/// A board task that was queued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedTask {
    pub step: KeysBoardStep,
    pub tenant_id: String,
    pub election_event_id: String,
    pub keys_ceremony_id: String,
}

/// A task queue that numbers the tasks it accepts.
#[derive(Default)]
pub struct MemoryKeysCeremonyTasks {
    queued: Mutex<Vec<QueuedTask>>,
    failing: Mutex<Option<KeysBoardStep>>,
}

impl MemoryKeysCeremonyTasks {
    pub fn queued(&self) -> Vec<QueuedTask> {
        self.queued.lock().expect("queued tasks lock").clone()
    }

    pub fn fail(&self, step: KeysBoardStep) {
        *self.failing.lock().expect("task failure lock") = Some(step);
    }

    fn queue(
        &self,
        step: KeysBoardStep,
        tenant_id: &str,
        election_event_id: &str,
        keys_ceremony_id: &str,
    ) -> Result<String> {
        if *self.failing.lock().expect("task failure lock") == Some(step) {
            return Err(anyhow!("{step:?} task failed"));
        }
        let mut queued = self.queued.lock().expect("queued tasks lock");
        queued.push(QueuedTask {
            step,
            tenant_id: tenant_id.to_string(),
            election_event_id: election_event_id.to_string(),
            keys_ceremony_id: keys_ceremony_id.to_string(),
        });
        Ok(format!("task-{}", queued.len()))
    }
}

impl KeysCeremonyTasks for MemoryKeysCeremonyTasks {
    async fn send_create_keys(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        keys_ceremony_id: &str,
    ) -> Result<String> {
        self.queue(
            KeysBoardStep::CreateKeys,
            tenant_id,
            election_event_id,
            keys_ceremony_id,
        )
    }

    async fn send_set_public_key(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        keys_ceremony_id: &str,
    ) -> Result<String> {
        self.queue(
            KeysBoardStep::SetPublicKey,
            tenant_id,
            election_event_id,
            keys_ceremony_id,
        )
    }
}
