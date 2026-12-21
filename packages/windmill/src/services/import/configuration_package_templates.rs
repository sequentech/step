// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A package's message templates, applied: each stored under its alias, as
//! the package carries it. A template the tenant doesn't have is created,
//! one it has as the package has it is left alone, and one it has otherwise
//! is replaced, every row with that alias, so applying never adds a second
//! template under one alias, however often the package is applied.
//!
//! Templates are the tenant's, so another event may draw its reports with
//! one the package would replace. A replacement that the other event's own
//! signed configuration (or its newest executed approval) doesn't approve,
//! or that changes the template of an event no signed configuration covers,
//! is refused rather than applied silently (meta#15660): the operator gives
//! the package's template its own alias instead.

use crate::postgres::configuration_packages::manifest_of_event;
use crate::services::import::configuration_package_apply::SectionPreview;
use crate::services::reports::approved_templates::approved_templates_for;
use anyhow::{anyhow, Result};
use deadpool_postgres::Transaction;
use sequent_core::election_config::manifest::template_sha256;
use sequent_core::election_config::package_templates::{signed_cells, PackageTemplate};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Who stored a template a package created.
pub const CREATED_BY: &str = "configuration-package";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TemplateAction {
    Create,
    Replace,
    Unchanged,
}

/// A stored template's content, as compared with the package's.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredTemplate {
    pub template: Value,
    pub communication_method: String,
    pub template_type: String,
}

impl StoredTemplate {
    fn of(template: &PackageTemplate) -> Self {
        StoredTemplate {
            template: template.template.clone(),
            communication_method: template.communication_method.clone(),
            template_type: template.template_type.clone(),
        }
    }
}

/// What applying does to each template, given the tenant's templates under
/// the package's aliases.
pub fn plan(
    templates: &[PackageTemplate],
    stored: &BTreeMap<String, Vec<StoredTemplate>>,
) -> Vec<TemplateAction> {
    templates
        .iter()
        .map(|template| match stored.get(&template.alias) {
            None => TemplateAction::Create,
            Some(rows) if rows.is_empty() => TemplateAction::Create,
            Some(rows) if rows.iter().all(|row| *row == StoredTemplate::of(template)) => {
                TemplateAction::Unchanged
            }
            Some(_) => TemplateAction::Replace,
        })
        .collect()
}

/// The section's preview rows: alias, name, kind and action.
pub fn changes(templates: &[PackageTemplate], actions: &[TemplateAction]) -> Value {
    Value::Array(
        templates
            .iter()
            .zip(actions)
            .map(|(template, action)| {
                json!({
                    "alias": template.alias,
                    "name": template.template.get("name").cloned().unwrap_or(Value::Null),
                    "type": template.template_type,
                    "action": action,
                })
            })
            .collect(),
    )
}

/// Another event that draws reports with a template under one of the
/// package's aliases.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedUse {
    pub election_event_id: String,
    /// The digests that event's signed configuration and its newest
    /// executed event approval accept for the alias; `None` for an event no
    /// signed configuration covers.
    pub approved: Option<Vec<String>>,
}

/// Why a template the package replaces may not be: another event shares it,
/// and the package's design isn't one that event approved.
pub fn shared_blockers(
    templates: &[PackageTemplate],
    actions: &[TemplateAction],
    shared: &BTreeMap<String, Vec<SharedUse>>,
) -> Vec<String> {
    let mut blockers = Vec::new();
    for (template, action) in templates.iter().zip(actions) {
        if *action != TemplateAction::Replace {
            continue;
        }
        let forms: Vec<String> = signed_cells(&template.template)
            .iter()
            .map(|cell| template_sha256(cell))
            .collect();
        for other in shared.get(&template.alias).into_iter().flatten() {
            let reason = match &other.approved {
                None => "which no signed configuration covers",
                Some(approved) if forms.iter().any(|form| approved.contains(form)) => continue,
                Some(_) => "whose signed configuration approved a different design",
            };
            blockers.push(format!(
                "template '{}' is shared with election event {}, {reason}: applying \
                 would silently change that event's reports; give this package's \
                 template its own alias",
                template.alias, other.election_event_id
            ));
        }
    }
    blockers
}

pub fn preview(
    templates: &[PackageTemplate],
    stored: &BTreeMap<String, Vec<StoredTemplate>>,
    shared: &BTreeMap<String, Vec<SharedUse>>,
) -> SectionPreview {
    let actions = plan(templates, stored);
    SectionPreview {
        needs_apply: actions
            .iter()
            .any(|action| *action != TemplateAction::Unchanged),
        changes: changes(templates, &actions),
        blockers: shared_blockers(templates, &actions, shared),
    }
}

/// The events, other than `own_events` and those of the configuration
/// `own_configuration` (its earlier revisions), whose reports name one of
/// the package's aliases, with what each approves for it.
pub async fn shared(
    tx: &Transaction<'_>,
    tenant: &Uuid,
    templates: &[PackageTemplate],
    own_events: &[String],
    own_configuration: Option<&str>,
) -> Result<BTreeMap<String, Vec<SharedUse>>> {
    let aliases: Vec<String> = templates.iter().map(|t| t.alias.clone()).collect();
    let own_events: Vec<Uuid> = own_events
        .iter()
        .filter_map(|id| Uuid::parse_str(id).ok())
        .collect();
    let rows = tx
        .query(
            "SELECT DISTINCT election_event_id::text AS event, template_alias AS alias
             FROM sequent_backend.report
             WHERE tenant_id = $1 AND template_alias = ANY($2)
               AND NOT (election_event_id = ANY($3))
             ORDER BY 1, 2",
            &[tenant, &aliases, &own_events],
        )
        .await?;
    let tenant_id = tenant.to_string();
    let mut shared: BTreeMap<String, Vec<SharedUse>> = BTreeMap::new();
    for row in rows {
        let event: String = row.get("event");
        let alias: String = row.get("alias");
        let approved = match manifest_of_event(tx, &tenant_id, &event).await? {
            None => None,
            Some((manifest, _)) => {
                if Some(manifest.configuration.external_id.as_str()) == own_configuration {
                    continue;
                }
                let mut approved: Vec<String> = manifest
                    .content
                    .reports
                    .iter()
                    .filter(|setting| setting.template.as_deref() == Some(alias.as_str()))
                    .filter_map(|setting| setting.template_sha256.clone())
                    .collect();
                approved.extend(
                    approved_templates_for(tx, &tenant_id, &event, None)
                        .await?
                        .remove(&alias)
                        .unwrap_or_default(),
                );
                Some(approved)
            }
        };
        shared.entry(alias).or_default().push(SharedUse {
            election_event_id: event,
            approved,
        });
    }
    Ok(shared)
}

/// The tenant's templates under the package's aliases.
pub async fn stored(
    tx: &Transaction<'_>,
    tenant: &Uuid,
    templates: &[PackageTemplate],
) -> Result<BTreeMap<String, Vec<StoredTemplate>>> {
    let aliases: Vec<String> = templates.iter().map(|t| t.alias.clone()).collect();
    let rows = tx
        .query(
            "SELECT alias, template, communication_method, type
             FROM sequent_backend.template
             WHERE tenant_id = $1 AND alias = ANY($2)
             ORDER BY alias, id",
            &[tenant, &aliases],
        )
        .await?;
    let mut stored: BTreeMap<String, Vec<StoredTemplate>> = BTreeMap::new();
    for row in rows {
        let alias: Option<String> = row.get("alias");
        let Some(alias) = alias else { continue };
        stored.entry(alias).or_default().push(StoredTemplate {
            template: row
                .get::<_, Option<Value>>("template")
                .unwrap_or(Value::Null),
            communication_method: row
                .get::<_, Option<String>>("communication_method")
                .unwrap_or_default(),
            template_type: row.get::<_, Option<String>>("type").unwrap_or_default(),
        });
    }
    Ok(stored)
}

/// Stores the package's templates in `tx`, one tenant's applications at a
/// time, and returns the preview rows of what it did. Refuses, storing
/// nothing, when a replacement would change another event's template
/// ([`shared_blockers`]).
pub async fn apply(
    tx: &Transaction<'_>,
    tenant: &Uuid,
    templates: &[PackageTemplate],
    own_events: &[String],
    own_configuration: Option<&str>,
) -> Result<Value> {
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        &[&format!("package-templates:{tenant}")],
    )
    .await?;
    let current = stored(tx, tenant, templates).await?;
    let actions = plan(templates, &current);
    let shared_with = shared(tx, tenant, templates, own_events, own_configuration).await?;
    let blockers = shared_blockers(templates, &actions, &shared_with);
    if !blockers.is_empty() {
        return Err(anyhow!(blockers.join("; ")));
    }
    for (template, action) in templates.iter().zip(&actions) {
        match action {
            TemplateAction::Unchanged => {}
            TemplateAction::Create => {
                tx.execute(
                    "INSERT INTO sequent_backend.template
                     (alias, tenant_id, template, created_by, created_at, updated_at,
                      communication_method, type)
                     VALUES ($1, $2, $3, $4, NOW(), NOW(), $5, $6)",
                    &[
                        &template.alias,
                        tenant,
                        &template.template,
                        &CREATED_BY,
                        &template.communication_method,
                        &template.template_type,
                    ],
                )
                .await?;
            }
            TemplateAction::Replace => {
                let changed = tx
                    .execute(
                        "UPDATE sequent_backend.template
                         SET template = $3, communication_method = $4, type = $5,
                             updated_at = NOW()
                         WHERE tenant_id = $1 AND alias = $2",
                        &[
                            tenant,
                            &template.alias,
                            &template.template,
                            &template.communication_method,
                            &template.template_type,
                        ],
                    )
                    .await?;
                if changed == 0 {
                    return Err(anyhow!(
                        "template '{}' changed while it was applied; preview again",
                        template.alias
                    ));
                }
            }
        }
    }
    Ok(changes(templates, &actions))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(alias: &str, body: &str) -> PackageTemplate {
        PackageTemplate {
            alias: alias.into(),
            template_type: "CREDENTIALS".into(),
            communication_method: "EMAIL".into(),
            template: json!({"alias":alias,"name":alias,"sms":{"message":body}}),
        }
    }

    #[test]
    fn templates_are_created_left_or_replaced_by_alias() {
        let wanted = [
            template("new", "a"),
            template("same", "b"),
            template("edited", "c"),
            template("twice", "d"),
        ];
        let stored = BTreeMap::from([
            ("same".to_string(), vec![StoredTemplate::of(&wanted[1])]),
            (
                "edited".to_string(),
                vec![StoredTemplate::of(&template("edited", "old"))],
            ),
            // Two rows under one alias, one of them different: both get the
            // package's, never a third.
            (
                "twice".to_string(),
                vec![
                    StoredTemplate::of(&wanted[3]),
                    StoredTemplate::of(&template("twice", "old")),
                ],
            ),
        ]);
        assert_eq!(
            plan(&wanted, &stored),
            [
                TemplateAction::Create,
                TemplateAction::Unchanged,
                TemplateAction::Replace,
                TemplateAction::Replace
            ]
        );
        let preview = preview(&wanted, &stored, &BTreeMap::new());
        assert!(preview.needs_apply);
        assert_eq!(
            preview.changes[0],
            json!({"alias":"new","name":"new","type":"CREDENTIALS","action":"create"})
        );
        let unchanged = preview_of_all_unchanged(&wanted);
        assert!(!unchanged.needs_apply);
    }

    fn report_template(alias: &str, document: &str) -> PackageTemplate {
        PackageTemplate {
            alias: alias.into(),
            template_type: "ELECTORAL_RESULTS".into(),
            communication_method: "DOCUMENT".into(),
            template: json!({"alias":alias,"name":alias,"document":document}),
        }
    }

    fn digest_of(template: &PackageTemplate) -> String {
        template_sha256(&signed_cells(&template.template)[0])
    }

    #[test]
    fn a_template_another_event_shares_is_never_replaced_silently() {
        let wanted = [report_template("er", "<h1>New</h1>")];
        let stored = BTreeMap::from([(
            "er".to_string(),
            vec![StoredTemplate::of(&report_template("er", "<h1>Old</h1>"))],
        )]);
        let other = |approved: Option<Vec<String>>| {
            BTreeMap::from([(
                "er".to_string(),
                vec![SharedUse {
                    election_event_id: "other-event".into(),
                    approved,
                }],
            )])
        };

        // Another signed event approved the old design: refused, naming it.
        let old = digest_of(&report_template("er", "<h1>Old</h1>"));
        let refused = preview(&wanted, &stored, &other(Some(vec![old])));
        assert_eq!(refused.blockers.len(), 1);
        assert!(refused.blockers[0].contains("'er'"));
        assert!(refused.blockers[0].contains("other-event"));

        // An event no signed configuration covers is refused too.
        assert_eq!(preview(&wanted, &stored, &other(None)).blockers.len(), 1);

        // One that approved the package's design (by its package or by an
        // executed approval) still resolves its digest: applied.
        let new = digest_of(&wanted[0]);
        assert!(preview(&wanted, &stored, &other(Some(vec![new])))
            .blockers
            .is_empty());

        // Creating or leaving a template alone changes nobody's.
        let same = BTreeMap::from([("er".to_string(), vec![StoredTemplate::of(&wanted[0])])]);
        assert!(preview(&wanted, &same, &other(None)).blockers.is_empty());
        assert!(preview(&wanted, &BTreeMap::new(), &other(None))
            .blockers
            .is_empty());
    }

    fn preview_of_all_unchanged(wanted: &[PackageTemplate]) -> SectionPreview {
        let stored = wanted
            .iter()
            .map(|t| (t.alias.clone(), vec![StoredTemplate::of(t)]))
            .collect();
        preview(wanted, &stored, &BTreeMap::new())
    }
}
