// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Portable demo: no fields copied from a tenant, original realm or runtime response.
use super::*;
use std::io::Write;

const TEMPLATE: &str = include_str!("../../../election-test-explorer/council-setup.json");

fn render(tag: &str) -> Result<String> {
    ensure!(tag.len() == 12 && tag.bytes().all(|b| b.is_ascii_hexdigit()));
    Ok(TEMPLATE.replace("{{tag}}", tag))
}

fn verify_links(rows: &Value, election: &str, contest: &str) -> Result<()> {
    let area = one(&rows["areas"])?;
    let link = one(&rows["links"])?;
    ensure!(area["name"] == "Council district" && text(&area["id"])? == text(&link["area_id"])?);
    ensure!(link["contest_id"] == contest && one(&rows["contests"])?["election_id"] == election);
    let title = |row: &Value| row["presentation"]["i18n"]["en"]["name"].clone();
    ensure!(title(one(&rows["contests"])?) == "Council seats");
    let election = one(&rows["elections"])?;
    ensure!(election["num_allowed_revotes"] == 1 && title(election) == "City council");
    let roster = array(&rows["candidates"])?;
    ensure!(
        roster.len() == fixture::CANDIDATES.len()
            && roster.iter().all(|row| row["contest_id"] == contest)
    );
    Ok(())
}

pub fn verify_and_stage(original: &Driver) -> Result<()> {
    let mut demo = Driver::new(0)?;
    let bytes = render(&demo.tag)?;
    // Import these exact bytes as another event, without a census or ceremony.
    phase(
        demo.import_configuration(bytes.as_bytes()),
        Check::SetupImport,
    )?;
    ensure!(
        demo.event != original.event
            && demo.election != original.election
            && demo.contest != original.contest
    );
    verify_persisted(&demo)?;
    demo.scratch.close()?;
    let mut staged = tempfile::NamedTempFile::new_in(OUT)?;
    staged.write_all(bytes.as_bytes())?;
    staged.persist_noclobber(Path::new(OUT).join("election-setup.json"))?;
    Ok(())
}

pub fn verify_persisted(demo: &Driver) -> Result<()> {
    let rows = phase(demo.query(None, "query ($event: uuid!) {
      areas: sequent_backend_area(where:{election_event_id:{_eq:$event}}){id name}
      links: sequent_backend_area_contest(where:{election_event_id:{_eq:$event}}){area_id contest_id}
      contests: sequent_backend_contest(where:{election_event_id:{_eq:$event}}){election_id presentation}
      elections: sequent_backend_election(where:{election_event_id:{_eq:$event}}){num_allowed_revotes presentation}
      candidates: sequent_backend_candidate(where:{election_event_id:{_eq:$event}}){contest_id}
    }",json!({"event":demo.event})), Check::SetupLinks)?;
    verify_links(&rows, &demo.election, &demo.contest)
        .map_err(|_| Failure::new(Check::SetupLinks, Observed::InvalidResponse))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_demo_matches_the_test_without_copying_its_realm() {
        let tag = "0123456789ab";
        let doc: Value = serde_json::from_str(&render(tag).unwrap()).unwrap();
        let source = fixture::document(tag).unwrap();
        assert!(doc["keycloak_event_realm"].is_null());
        assert!(render("malformed").is_err());
        for key in ["voting_channels", "external_id", "num_allowed_revotes"] {
            assert_eq!(doc["elections"][0][key], source["elections"][0][key]);
        }
        for key in fixture::rules().as_object().unwrap().keys() {
            assert_eq!(doc["contests"][0][key], source["contests"][0][key]);
        }
        for (i, name) in fixture::CANDIDATES.iter().enumerate() {
            assert_eq!(
                doc["candidates"][i]["presentation"]["i18n"]["en"]["name"],
                *name
            );
        }
        let mut rows = doc.clone();
        rows["links"] = doc["area_contests"].clone();
        let validate = |rows: &Value| {
            verify_links(
                rows,
                doc["elections"][0]["id"].as_str().unwrap(),
                doc["contests"][0]["id"].as_str().unwrap(),
            )
        };
        validate(&rows).unwrap();
        rows["links"][0]["area_id"] = json!("other");
        assert!(validate(&rows).is_err());
        rows["links"] = doc["area_contests"].clone();
        rows["candidates"][0]["contest_id"] = json!("other");
        assert!(validate(&rows).is_err());
    }
}
