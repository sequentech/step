// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Finds out who somebody is from what they know about themselves and one secret, instead of from a name.
//!
//! What people know about themselves is not secret, and several can have it in common. So the secret decides among them, and
//! failures count in two places:
//!
//! - If only one person comes into question, the failure is theirs, as with any other login.
//! - Otherwise it counts for this combination of values, which has to wait after too many of them. Unless the realm wants
//!   something else it counts for everybody who comes into question too.
//!
//! Whoever fails learns nothing: neither what was wrong, nor whether anybody has these values. Where there is nothing to
//! compare, a comparison with nobody takes the time.

use crate::{
    sealed::{self, Master, Scope},
    settings::{Settings, Unreadable},
};
use ironkeep::{
    ik_core::{
        Realm, Result,
        lockout::{Factor, Verdict},
        profile::Attribute,
    },
    ik_crypto::{Secret, digest, encoding::hex},
    ik_login::Turn,
    ik_store::{Match, Page, UserFilter, UserRow},
};
use serde_json::Value;
use std::collections::BTreeMap;

/// The kind of the counters for combinations of values.
const TRIES: &str = "sequent-values";
/// Characters of a value. No attribute is longer.
const LONGEST: usize = 2048;
/// The error for everything that somebody could try out.
pub const WRONG: &str = "invalid_user_credentials";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchPolicy {
    /// Nobody gets in with a secret that several of the people in question have.
    RejectAmbiguous,
    /// The first one with this secret gets in. Only for realms where no two people have the same.
    FirstMatch,
}

/// What the secret is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Credential {
    Password,
    /// A value that the platform has sealed into this attribute.
    Attribute(String),
}

/// The settings that both steps have in common.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    pub credential: Credential,
    pub matching: MatchPolicy,
    /// More people than that are not compared.
    most: usize,
    /// So many failures of one combination, in so many seconds.
    tries: i64,
    window: i64,
    /// More rows than that are not read.
    rows: i64,
    /// Whether a failure that is nobody's in particular counts for everybody in question.
    charges_all: bool,
}

impl Rules {
    pub fn read(settings: &impl Settings) -> std::result::Result<Self, Unreadable> {
        let uses_password = settings.choice("credentialPolicy", &[("PASSWORD", true), ("SECRET_ATTRIBUTE", false)])?;
        let matching = [("REJECT_AMBIGUOUS", MatchPolicy::RejectAmbiguous), ("FIRST_MATCH", MatchPolicy::FirstMatch)];
        let matching = settings.choice("matchPolicy", &matching)?;
        let credential = if uses_password {
            Credential::Password
        } else {
            let name = "credentialSecretAttribute";
            let attribute = settings.text(name).map(str::trim).filter(|attribute| !attribute.is_empty());
            if matching != MatchPolicy::RejectAmbiguous {
                return Err(Unreadable("matchPolicy"));
            }
            Credential::Attribute(attribute.ok_or(Unreadable(name))?.to_owned())
        };
        let policies = [("CHARGE_VIABLE_CANDIDATES", true), ("TUPLE_ONLY", false)];
        Ok(Self {
            credential,
            matching,
            most: usize::try_from(settings.number("maxCandidates", 10, 1)?).unwrap_or(usize::MAX),
            tries: settings.number("tupleMaxFailures", 10, 1)?,
            window: settings.number("tupleFailureWindowSeconds", 60, 1)?,
            rows: settings.number("maxAttributeLookupResults", 5000, 1)?,
            charges_all: settings.choice("sharedCandidateFailurePolicy", &policies)?,
        })
    }
}

/// Why nobody gets in. For the event: people always read the same.
#[derive(Clone, Debug)]
pub struct Failure {
    pub error: &'static str,
    /// Whose failure it was.
    pub user: Option<Box<UserRow>>,
}

const NOBODY: Failure = Failure { error: WRONG, user: None };

/// What a sealed attribute needs.
struct Seal {
    master: Master,
    tenant: String,
    event: String,
    attribute: String,
}

impl Seal {
    fn of(realm: &Realm, attribute: &str, asked: &[String]) -> std::result::Result<Self, &'static str> {
        let Some((tenant, event)) = sealed::event_of(realm) else { return Err("only realms of events have secrets") };
        if !realm.profile.attribute(attribute).is_some_and(is_secret) {
            return Err("the profile does not say that the attribute is secret");
        }
        if asked.iter().any(|name| name == attribute || realm.profile.attribute(name).is_some_and(is_secret)) {
            return Err("people cannot be found by a secret");
        }
        let master = Master::of_program().ok_or("the program has no usable MASTER_SECRET")?;
        Ok(Self { master, tenant: tenant.to_owned(), event: event.to_owned(), attribute: attribute.to_owned() })
    }

    fn fits(&self, user: &UserRow, given: &Secret) -> bool {
        let values = user.attributes.0.get(&self.attribute).map(Vec::as_slice).unwrap_or_default();
        let Self { master, tenant, event, attribute } = self;
        sealed::is_one_of(master, Scope { tenant, event, user: &user.id, attribute }, values, given)
    }
}

/// Whether the profile marks an attribute as one that nobody may read.
pub fn is_secret(attribute: &Attribute) -> bool {
    let mark = attribute.rep.annotations.as_ref().and_then(|annotations| annotations.get("sequent.secret"));
    match mark {
        Some(Value::Bool(is_secret)) => *is_secret,
        Some(Value::String(text)) => text.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn is(name: &str, attribute: &str) -> bool {
    attribute.eq_ignore_ascii_case(name)
}

/// The same for the same values, in any order and in upper or lower case.
fn combination(values: &BTreeMap<&str, &str>) -> String {
    // The lengths tell where a value ends, whatever is in it.
    let one = |(name, value): (&&str, &&str)| {
        let value = value.to_lowercase();
        format!("{}:{name}{}:{value}", name.len(), value.len())
    };
    hex(digest::sha256(values.iter().map(one).collect::<String>()))
}

fn filter_for(values: &BTreeMap<&str, &str>) -> UserFilter {
    let mut filter = UserFilter { people: true, ..UserFilter::default() };
    for (name, value) in values {
        let exact = || Some(Match::Exact(value.to_lowercase()));
        match *name {
            name if is("username", name) => filter.username = exact(),
            name if is("email", name) => filter.email = exact(),
            "firstName" => filter.first_name = Some(Match::Exact((*value).to_owned())),
            "lastName" => filter.last_name = Some(Match::Exact((*value).to_owned())),
            name => filter.attributes.push((name.to_owned(), (*value).to_owned())),
        }
    }
    filter
}

/// Looks for the one person with these values and this secret. If there is one, the turn goes on as them, and they have
/// proven who they are. `values` are those of the attributes in `asked`.
pub async fn resolve(
    turn: &mut Turn,
    step: &str,
    rules: &Rules,
    asked: &[String],
    values: &BTreeMap<String, String>,
    secret: &Secret,
) -> Result<std::result::Result<(), Failure>> {
    let realm = turn.realm.clone();
    let seal = match &rules.credential {
        Credential::Password => None,
        Credential::Attribute(attribute) => match Seal::of(&realm, attribute, asked) {
            Ok(seal) => Some(seal),
            Err(why) => {
                crate::settings::complain(&realm, step, why);
                return in_vain(turn, secret).await;
            }
        },
    };
    if asked.is_empty() {
        crate::settings::complain(&realm, step, "it asks for nothing");
        return in_vain(turn, secret).await;
    }
    let given = |name: &'_ String| values.get(name).map(|value| value.trim()).filter(|value| !value.is_empty());
    let known: BTreeMap<&str, &str> = asked.iter().filter_map(|name| Some((name.as_str(), given(name)?))).collect();
    let is_complete = asked.iter().all(|name| known.contains_key(name.as_str()));
    // The database has no text with that character.
    let is_odd = known.values().any(|value| value.chars().count() > LONGEST || value.contains('\0'));
    if !is_complete || is_odd || secret.expose().trim().is_empty() {
        return in_vain(turn, secret).await;
    }
    let tries = Tries { key: combination(&known), most: rules.tries, window: rules.window };
    if tries.are_too_many(turn).await? {
        return in_vain(turn, secret).await;
    }

    if let Some((_, name)) = known.iter().find(|(name, _)| is("username", name)) {
        // Somebody from a directory may not be here yet.
        turn.web.seek_user(&realm, name).await?;
    }
    let mut people = {
        let page = Page::new(0, rules.rows.saturating_add(1));
        turn.web.store.get().await?.users(&realm.id, &filter_for(&known), page).await?
    };
    let is_cut = i64::try_from(people.len()).unwrap_or(i64::MAX) > rules.rows;
    people.retain(|user| user.enabled);
    if people.is_empty() || is_cut || people.len() > rules.most {
        if !people.is_empty() {
            tracing::warn!(realm = realm.name, authenticator = step, "too many people have the values of a login");
        }
        tries.take(turn).await?;
        return in_vain(turn, secret).await;
    }
    match seal {
        Some(seal) => by_attribute(turn, rules, &tries, people, &seal, secret).await,
        None => by_password(turn, rules, &tries, people, secret).await,
    }
}

/// Nobody comes into question. The answer takes as long as a comparison.
async fn in_vain(turn: &Turn, secret: &Secret) -> Result<std::result::Result<(), Failure>> {
    turn.web.compare_with_nobody(&turn.realm, secret).await?;
    Ok(Err(NOBODY))
}

/// The same if the settings of a step cannot be read.
pub async fn refuse(turn: &Turn, secret: &Secret) -> Result<Failure> {
    turn.web.compare_with_nobody(&turn.realm, secret).await?;
    Ok(NOBODY)
}

/// The failures of a combination of values.
struct Tries {
    key: String,
    most: i64,
    window: i64,
}

impl Tries {
    async fn are_too_many(&self, turn: &Turn) -> Result<bool> {
        let (conn, now) = (turn.web.store.get().await?, turn.web.clock.millis());
        Ok(conn.counted(&turn.realm.id, TRIES, &self.key, now).await? >= self.most)
    }

    /// Takes one of the tries. This comes before anything is compared, so that many requests at the same time get no more
    /// of them than one after the other. False if there is none left. [`Self::forget`] gives them back.
    async fn take(&self, turn: &Turn) -> Result<bool> {
        let now = turn.web.clock.millis();
        let end = now.saturating_add(self.window.saturating_mul(1000));
        Ok(turn.web.store.get().await?.count(&turn.realm.id, TRIES, &self.key, now, end).await? <= self.most)
    }

    /// The same if a failure would be that of one person: then it counts for them, unless the realm does not count those.
    async fn take_for_one(&self, turn: &Turn) -> Result<bool> {
        if turn.realm.settings.brute_force.enabled { Ok(true) } else { self.take(turn).await }
    }

    /// The secret was right.
    async fn forget(&self, turn: &Turn) -> Result<()> {
        Ok(turn.web.store.get().await?.forget_count(&turn.realm.id, TRIES, &self.key).await?)
    }
}

/// Those of several people who do not have to wait. Whoever has to is not compared.
async fn not_locked(turn: &Turn, people: &[UserRow]) -> Result<Vec<UserRow>> {
    if !turn.realm.settings.brute_force.enabled {
        return Ok(people.to_vec());
    }
    let (conn, now) = (turn.web.store.get().await?, turn.web.clock.now());
    let mut free = Vec::with_capacity(people.len());
    for user in people {
        let failures = turn.web.failures(&conn, &turn.realm, &user.id).await?;
        if !failures.is_out && failures.locked_until <= now {
            free.push(user.clone());
        }
    }
    Ok(free)
}

async fn by_password(
    turn: &mut Turn,
    rules: &Rules,
    tries: &Tries,
    people: Vec<UserRow>,
    password: &Secret,
) -> Result<std::result::Result<(), Failure>> {
    let free = if people.len() == 1 { people } else { not_locked(turn, &people).await? };
    let has_try = if free.len() == 1 { tries.take_for_one(turn).await? } else { tries.take(turn).await? };
    if !has_try || free.is_empty() {
        return in_vain(turn, password).await;
    }
    if let [user] = free.as_slice() {
        // Like any other login: the failure is theirs, and whoever is locked is not compared.
        return Ok(match turn.compare_password(Some(user.clone()), &user.username, password).await? {
            None => {
                tries.forget(turn).await?;
                Ok(())
            }
            Some(error) => Err(Failure { error, user: Some(Box::new(user.clone())) }),
        });
    }
    let mut right = Vec::new();
    for user in &free {
        let proof = turn.web.proof_by_password(&turn.realm, &user.id).await?;
        if turn.web.compare_password_uncounted(&turn.realm, user, password).await? {
            right.push((user, proof));
            if rules.matching == MatchPolicy::FirstMatch {
                break;
            }
        }
    }
    if let [(user, proof)] = right.as_slice()
        && let Some(user) = let_in(turn, tries, user).await?
    {
        turn.set_user(user);
        turn.proven_by_password(*proof);
        return Ok(Ok(()));
    }
    if right.len() == 1 {
        // The secret was right, but too much was tried in the meantime.
        return Ok(Err(NOBODY));
    }
    if right.len() > 1 {
        tracing::warn!(realm = turn.realm.name, "several people with the same values have the same password");
    }
    fail_for_all(turn, rules, &free).await
}

async fn by_attribute(
    turn: &mut Turn,
    rules: &Rules,
    tries: &Tries,
    people: Vec<UserRow>,
    seal: &Seal,
    secret: &Secret,
) -> Result<std::result::Result<(), Failure>> {
    turn.web.compare_with_nobody(&turn.realm, secret).await?;
    let has_try = if people.len() == 1 { tries.take_for_one(turn).await? } else { tries.take(turn).await? };
    if !has_try {
        return Ok(Err(NOBODY));
    }
    if let [user] = people.as_slice() {
        // Compared inside, where many attempts at the same time go one after the other as soon as few are left.
        let verdict = attempt(turn, user, async { Ok(seal.fits(user, secret)) }).await?;
        return match after(turn, tries, user, verdict).await? {
            Some(user) => {
                turn.set_user(user);
                turn.proven_by("pwd");
                Ok(Ok(()))
            }
            None => Ok(Err(Failure {
                error: verdict.event_error(WRONG).unwrap_or(WRONG),
                user: Some(Box::new(user.clone())),
            })),
        };
    }
    let free = not_locked(turn, &people).await?;
    // Locked people count as well: a secret that two have is nobody's.
    let mut right = Vec::new();
    for user in &people {
        if seal.fits(user, secret) {
            right.push(user);
        }
    }
    if let [user] = right.as_slice()
        && free.iter().any(|other| other.id == user.id)
    {
        let Some(user) = let_in(turn, tries, user).await? else { return Ok(Err(NOBODY)) };
        turn.set_user(user);
        turn.proven_by("pwd");
        return Ok(Ok(()));
    }
    if let [user] = free.as_slice() {
        let verdict = attempt(turn, user, async { Ok(false) }).await?;
        return Ok(Err(Failure {
            error: verdict.event_error(WRONG).unwrap_or(WRONG),
            user: Some(Box::new(user.clone())),
        }));
    }
    fail_for_all(turn, rules, &free).await
}

/// Whether somebody with the right secret gets in now. Many attempts at the same time could all have begun before the first
/// one failed, so the failures of this person have the last word.
async fn let_in(turn: &Turn, tries: &Tries, user: &UserRow) -> Result<Option<UserRow>> {
    let verdict = attempt(turn, user, async { Ok(true) }).await?;
    after(turn, tries, user, verdict).await
}

/// The person as they are after an attempt, if it let them in. The tries are theirs again then.
async fn after(turn: &Turn, tries: &Tries, user: &UserRow, verdict: Verdict) -> Result<Option<UserRow>> {
    if verdict != Verdict::Right {
        return Ok(None);
    }
    let user = if user.federation_link.is_some() {
        turn.web.user_after_check(&turn.realm, &user.id, &user.username).await?
    } else {
        Some(user.clone())
    };
    if user.is_some() {
        tries.forget(turn).await?;
    }
    Ok(user)
}

async fn attempt(turn: &Turn, user: &UserRow, check: impl Future<Output = Result<bool>>) -> Result<Verdict> {
    turn.web.attempt(&turn.realm, user, Factor::First, turn.call.ip, check).await
}

async fn fail_for_all(turn: &Turn, rules: &Rules, people: &[UserRow]) -> Result<std::result::Result<(), Failure>> {
    if rules.charges_all && turn.realm.settings.brute_force.enabled {
        for user in people {
            attempt(turn, user, async { Ok(false) }).await?;
        }
    }
    Ok(Err(NOBODY))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::settings::tests::table;

    #[test]
    fn rules_have_defaults_and_no_doubts() {
        let usual = Rules {
            credential: Credential::Password,
            matching: MatchPolicy::RejectAmbiguous,
            most: 10,
            tries: 10,
            window: 60,
            rows: 5000,
            charges_all: true,
        };
        assert_eq!(Rules::read(&table(&[])).unwrap(), usual);
        let own = [
            ("matchPolicy", "first_match"),
            ("maxCandidates", "3"),
            ("tupleMaxFailures", "4"),
            ("tupleFailureWindowSeconds", "5"),
            ("maxAttributeLookupResults", "6"),
            ("sharedCandidateFailurePolicy", "tuple_only"),
        ];
        let wanted = Rules {
            matching: MatchPolicy::FirstMatch,
            most: 3,
            tries: 4,
            window: 5,
            rows: 6,
            charges_all: false,
            ..usual.clone()
        };
        assert_eq!(Rules::read(&table(&own)).unwrap(), wanted);
        let sealed = [("credentialPolicy", "secret_attribute"), ("credentialSecretAttribute", " pin ")];
        let wanted = Rules { credential: Credential::Attribute("pin".to_owned()), ..usual };
        assert_eq!(Rules::read(&table(&sealed)).unwrap(), wanted);
        let wrong: [(&[(&str, &str)], &str); 7] = [
            (&[("credentialPolicy", "PIN")], "credentialPolicy"),
            (&[("credentialPolicy", "SECRET_ATTRIBUTE")], "credentialSecretAttribute"),
            (&[sealed[0], sealed[1], ("matchPolicy", "FIRST_MATCH")], "matchPolicy"),
            (&[("matchPolicy", "ANY")], "matchPolicy"),
            (&[("sharedCandidateFailurePolicy", "NONE")], "sharedCandidateFailurePolicy"),
            (&[("maxCandidates", "many")], "maxCandidates"),
            (&[("tupleMaxFailures", "0")], "tupleMaxFailures"),
        ];
        for (settings, name) in wrong {
            assert_eq!(Rules::read(&table(settings)), Err(Unreadable(name)), "{settings:?}");
        }
    }

    #[test]
    fn a_combination_is_the_same_however_it_is_typed() {
        let one = combination(&BTreeMap::from([("a", "X"), ("b", "y")]));
        assert_eq!(one, combination(&BTreeMap::from([("b", "Y"), ("a", "x")])));
        assert_ne!(one, combination(&BTreeMap::from([("a", "xb"), ("b", "")])));
        assert_ne!(one, combination(&BTreeMap::from([("a", "x")])));
    }
}
