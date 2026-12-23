// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::core::{Candidate, Contest, Election, ElectionEvent};
use crate::ballot::{
    CandidatePresentation, ContestPresentation, ElectionEventPresentation,
    ElectionEventStatistics, ElectionEventStatus, ElectionPresentation,
    ElectionStatistics, ElectionStatus,
};
use anyhow::{anyhow, Result};
use borsh::{BorshDeserialize, BorshSerialize};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::default::Default;
use strum_macros::{Display, EnumString};

#[derive(PartialEq, Eq, Debug, Clone, Deserialize)]
pub struct VotingChannels {
    pub online: Option<bool>,
    pub kiosk: Option<bool>,
    pub telephone: Option<bool>,
    pub paper: Option<bool>,
}

#[derive(PartialEq, Eq, Debug, Clone, Deserialize)]
pub struct BulletinBoardReference {
    pub id: i64,
    pub database_name: String,
    pub is_archived: bool,
}

impl ElectionEvent {
    pub fn validate(&self) -> Result<()> {
        if let Some(presentation) = &self.presentation {
            serde_json::from_value::<ElectionEventPresentation>(
                presentation.clone(),
            )?;
        }

        if let Some(voting_channels) = &self.voting_channels {
            serde_json::from_value::<VotingChannels>(voting_channels.clone())?;
        }

        if let Some(status) = &self.status {
            serde_json::from_value::<ElectionEventStatus>(status.clone())?;
        }

        if let Some(statistics) = &self.statistics {
            serde_json::from_value::<ElectionEventStatistics>(
                statistics.clone(),
            )?;
        }

        if let Some(bulletin_board_reference) = &self.bulletin_board_reference {
            serde_json::from_value::<BulletinBoardReference>(
                bulletin_board_reference.clone(),
            )?;
        }

        Ok(())
    }
}

impl Election {
    pub fn validate(&self) -> Result<()> {
        if let Some(presentation) = &self.presentation {
            serde_json::from_value::<ElectionPresentation>(
                presentation.clone(),
            )?;
        }

        if let Some(voting_channels) = &self.voting_channels {
            serde_json::from_value::<VotingChannels>(voting_channels.clone())?;
        }

        if let Some(status) = &self.status {
            serde_json::from_value::<ElectionStatus>(status.clone())?;
        }

        if let Some(statistics) = &self.statistics {
            serde_json::from_value::<ElectionStatistics>(statistics.clone())?;
        }

        Ok(())
    }
}

impl Contest {
    pub fn validate(&self) -> Result<()> {
        if let Some(presentation) = &self.presentation {
            serde_json::from_value::<ContestPresentation>(
                presentation.clone(),
            )?;
        }

        Ok(())
    }
}

impl Candidate {
    pub fn validate(&self) -> Result<()> {
        if let Some(presentation) = &self.presentation {
            serde_json::from_value::<CandidatePresentation>(
                presentation.clone(),
            )?;
        }

        Ok(())
    }
}

#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum TasksExecutionStatus {
    #[default]
    IN_PROGRESS,
    SUCCESS,
    FAILED,
    CANCELLED,
}

/// Live progress of a running task, stored in `tasks_execution.progress`.
/// Every field is optional for readers, and unknown fields are ignored, so
/// that servers and portals of different versions understand each other.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone, Default)]
#[serde(default)]
pub struct TaskProgress {
    /// 0 to 100. Absent while the total amount of work is unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percentage: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<TaskProgressMessage>,
    /// What `done` and `total` count, for example "files".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

/// What a task is doing now.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone, Default)]
#[serde(default)]
pub struct TaskProgressMessage {
    /// Translation key in the Admin Portal, under `tasksScreen.progress`.
    pub key: String,
    /// English text, for portals that don't know the key.
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn task_progress_reads_partial_and_newer_values() {
        let progress: TaskProgress = serde_json::from_value(json!({
            "message": {"key": "ballotPublication.uploading"},
            "done": 38400,
            "added_later": true
        }))
        .unwrap();
        assert_eq!(progress.done, Some(38400));
        assert_eq!(progress.percentage, None);
        assert_eq!(progress.message.unwrap().text, "");
    }

    #[test]
    fn task_progress_leaves_out_unknown_values() {
        let progress = TaskProgress {
            done: Some(41200),
            updated_at: Some("2026-12-22T18:16:31Z".parse().unwrap()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(progress).unwrap(),
            json!({"done": 41200, "updated_at": "2026-12-22T18:16:31Z"})
        );
    }
}
