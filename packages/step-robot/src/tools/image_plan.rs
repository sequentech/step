// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot image-plan`: which images a Robot run needs, from the resolved
//! Compose configuration. Ported from `scripts/e2e/image_plan.py`.
//!
//! ```text
//! docker compose config --format json | step-robot image-plan MODE SERVICE...
//! ```
//!
//! The run starts the given services and everything they depend on. Each of
//! those services either builds its image here, reuses an image another service
//! builds (the same name: never pulled, must be present), or runs a published
//! image that is pulled. Base images of the builds are only needed while
//! building.
//!
//! MODE is one of: saved (the images to build, save and check), buildable (one
//! service that builds each saved image), pulled (the services to pull) or plan
//! (all three, for the log).

use std::collections::BTreeMap;
use std::io::Read as _;

use anyhow::{anyhow, bail, Context as _, Result};
use indexmap::IndexMap;
use serde_json::Value as Json;

const USAGE: &str = "docker compose config --format json | step-robot image-plan MODE SERVICE...";

/// What a run of the requested services needs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// The requested services and their dependencies, in the order found.
    pub started: Vec<String>,
    /// Started services that build their image: service → image.
    pub built: BTreeMap<String, String>,
    /// Started services that run an image another service builds.
    pub reused: BTreeMap<String, String>,
    /// Started services that run a published image.
    pub pulled: BTreeMap<String, String>,
    /// The images built here (or loaded from the build job), sorted.
    pub saved: Vec<String>,
    /// One service that builds each saved image, a started one where there is one.
    pub buildable: Vec<String>,
}

fn image(service: &Json) -> String {
    match service.get("image") {
        Some(Json::String(image)) => image.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn builds(service: &Json) -> bool {
    service.get("build").is_some_and(|build| {
        !matches!(build, Json::Null | Json::Bool(false))
            && build != &Json::Object(serde_json::Map::new())
            && build != &Json::String(String::new())
    })
}

/// The requested services and everything they depend on.
///
/// # Errors
/// A service Compose does not have.
pub fn closure(services: &IndexMap<String, Json>, requested: &[String]) -> Result<Vec<String>> {
    let mut found: Vec<String> = Vec::new();
    let mut pending: std::collections::VecDeque<String> = requested.iter().cloned().collect();
    while let Some(name) = pending.pop_front() {
        if found.contains(&name) {
            continue;
        }
        let service = services.get(&name).ok_or_else(|| {
            anyhow!(
                "Compose has no service {}",
                crate::libraries::py::repr_str(&name)
            )
        })?;
        found.push(name);
        if let Some(Json::Object(depends)) = service.get("depends_on") {
            pending.extend(depends.keys().cloned());
        } else if let Some(Json::Array(depends)) = service.get("depends_on") {
            pending.extend(depends.iter().filter_map(|d| d.as_str().map(String::from)));
        }
    }
    Ok(found)
}

/// The plan for starting the requested services.
///
/// # Errors
/// A service Compose does not have.
pub fn plan(services: &IndexMap<String, Json>, requested: &[String]) -> Result<Plan> {
    let started = closure(services, requested)?;
    let mut builders: IndexMap<String, Vec<String>> = IndexMap::new();
    for (name, service) in services {
        if builds(service) {
            builders
                .entry(image(service))
                .or_default()
                .push(name.clone());
        }
    }
    let mut result = Plan::default();
    for name in &started {
        let service = &services[name];
        let image = image(service);
        if builds(service) {
            result.built.insert(name.clone(), image);
        } else if builders.contains_key(&image) {
            result.reused.insert(name.clone(), image);
        } else {
            result.pulled.insert(name.clone(), image);
        }
    }
    let saved: std::collections::BTreeSet<String> = result
        .built
        .values()
        .chain(result.reused.values())
        .cloned()
        .collect();
    for image in &saved {
        let all = &builders[image];
        let mine = all.iter().find(|name| started.contains(name));
        result.buildable.push(mine.unwrap_or(&all[0]).clone());
    }
    result.saved = saved.into_iter().collect();
    result.started = started;
    Ok(result)
}

/// The plan as the log shows it.
pub fn describe(result: &Plan) -> String {
    let listing = |items: &BTreeMap<String, String>| {
        let text = items
            .iter()
            .map(|(name, image)| format!("{name} ({image})"))
            .collect::<Vec<_>>()
            .join(", ");
        if text.is_empty() {
            "none".to_string()
        } else {
            text
        }
    };
    [
        format!(
            "Built here, or loaded from the build job: {}",
            listing(&result.built)
        ),
        format!("Reusing a built image: {}", listing(&result.reused)),
        format!("Pulled: {}", listing(&result.pulled)),
    ]
    .join("\n")
}

/// The output for a mode and the resolved configuration's text.
///
/// # Errors
/// Configuration that is not Compose's JSON, or a service it does not have.
pub fn output(mode: &str, config: &str, requested: &[String]) -> Result<String> {
    let config: Json = serde_json::from_str(config).context("reading the Compose configuration")?;
    let services: IndexMap<String, Json> = match config.get("services") {
        Some(Json::Object(services)) => services.clone().into_iter().collect(),
        _ => bail!("the Compose configuration has no services"),
    };
    let result = plan(&services, requested)?;
    let lines = match mode {
        "plan" => return Ok(format!("{}\n", describe(&result))),
        "pulled" => result.pulled.keys().cloned().collect(),
        "saved" => result.saved,
        _ => result.buildable,
    };
    Ok(lines.iter().map(|line| format!("{line}\n")).collect())
}

/// `step-robot image-plan MODE SERVICE...`, reading the configuration on stdin.
///
/// # Errors
/// Configuration that is not Compose's JSON, or a service it does not have.
pub fn run(args: &[String]) -> Result<u8> {
    let Some(mode) = args
        .first()
        .filter(|mode| ["saved", "buildable", "pulled", "plan"].contains(&mode.as_str()))
    else {
        eprintln!("{USAGE}");
        return Ok(2);
    };
    let mut config = String::new();
    std::io::stdin()
        .read_to_string(&mut config)
        .context("reading stdin")?;
    print!("{}", output(mode, &config, &args[1..])?);
    Ok(0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    //! `test_robot.py`'s ImagePlanTests (the Compose case is in `tests/harness_stack.rs`).
    use super::*;

    fn graph() -> Json {
        serde_json::json!({
            "init": {"image": "alpine"},
            "db": {"image": "robot-db:t", "build": {"context": "db"}, "depends_on": {"init": {}}},
            "db-keys": {"image": "robot-db:t", "depends_on": {"init": {}}},
            "api": {"image": "robot-runtime:t", "build": {"context": "."}, "depends_on": {"db": {}, "queue": {}}},
            "worker": {"image": "robot-runtime:t", "depends_on": {"api": {}}},
            "queue": {"image": "rabbitmq:3"},
            "unused": {"image": "robot-unused:t", "build": {"context": "u"}},
        })
    }

    fn services() -> IndexMap<String, Json> {
        graph().as_object().unwrap().clone().into_iter().collect()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    fn map(items: &[(&str, &str)]) -> BTreeMap<String, String> {
        items
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    /// Every image of the started closure is loaded or pulled, never both.
    pub fn check_complete(services: &IndexMap<String, Json>, result: &Plan) {
        for name in &result.started {
            let image = image(&services[name]);
            assert!(
                result.saved.contains(&image) || result.pulled.values().any(|p| *p == image),
                "{name}"
            );
        }
        assert!(!result.pulled.values().any(|p| result.saved.contains(p)));
    }

    #[test]
    fn dependencies_outside_the_list_are_planned_and_reused_images_never_pulled() {
        let services = services();
        let result = plan(&services, &strings(&["worker", "db-keys"])).unwrap();
        let mut started = result.started.clone();
        started.sort();
        assert_eq!(
            started,
            strings(&["api", "db", "db-keys", "init", "queue", "worker"])
        );
        assert_eq!(
            result.pulled,
            map(&[("init", "alpine"), ("queue", "rabbitmq:3")])
        );
        assert_eq!(
            result.reused,
            map(&[("db-keys", "robot-db:t"), ("worker", "robot-runtime:t")])
        );
        assert_eq!(result.saved, strings(&["robot-db:t", "robot-runtime:t"]));
        let mut buildable = result.buildable.clone();
        buildable.sort();
        assert_eq!(buildable, strings(&["api", "db"]));
        check_complete(&services, &result);
        assert_eq!(
            plan(&services, &strings(&["missing"]))
                .unwrap_err()
                .to_string(),
            "Compose has no service 'missing'"
        );
    }

    #[test]
    fn the_command_line_prints_one_item_per_line_and_nothing_when_empty() {
        let config = serde_json::json!({"services": graph()}).to_string();
        assert_eq!(
            output("pulled", &config, &strings(&["worker"])).unwrap(),
            "init\nqueue\n"
        );
        assert_eq!(
            output("pulled", &config, &strings(&["db-keys", "db"])).unwrap(),
            "init\n"
        );
        assert!(output("plan", &config, &strings(&["worker"]))
            .unwrap()
            .contains("Pulled: init (alpine), queue (rabbitmq:3)"));
        assert_eq!(output("saved", &config, &strings(&["queue"])).unwrap(), "");
        assert_eq!(run(&strings(&["bogus"])).unwrap(), 2);
        assert_eq!(run(&[]).unwrap(), 2);
    }
}
