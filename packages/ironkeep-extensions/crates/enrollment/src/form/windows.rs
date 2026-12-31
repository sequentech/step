// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! When each post takes enrollments.
//!
//! The platform writes the attribute [`REALM_ATTRIBUTE`] of the realm: an object with the options of the field
//! [`POST_FIELD`] as keys. Each has a window, `{election_id, opens_at, closes_at, time_zone, close_time_zone}`, where
//! `null` means that this side has no limit, or `{problem}` if the platform could not tell which window it is.
//!
//! Nothing passes unchecked: whatever cannot be read refuses the registration.

use ironkeep::ik_core::{Realm, text::Texts};
use jiff::{Timestamp, tz::TimeZone};
use serde::Deserialize;
use serde_json::{Map, Value};

pub const REALM_ATTRIBUTE: &str = "enrollment_windows";
/// The attribute of users that says for which post they vote.
pub const POST_FIELD: &str = "embassy";

/// The problem of what we cannot read ourselves.
const UNREADABLE: &str = "unreadable";

/// Where a post stands at a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Before,
    Open,
    Closed,
    /// Nobody can tell, so nobody enrolls.
    NotConfigured,
}

impl State {
    /// As pages know it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::Open => "open",
            Self::Closed => "closed",
            Self::NotConfigured => "not-configured",
        }
    }
}

/// A time zone with its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    pub name: String,
    zone: TimeZone,
}

impl Zone {
    pub fn utc() -> Self {
        Self { name: "UTC".to_owned(), zone: TimeZone::UTC }
    }

    fn of(name: &str) -> Option<Self> {
        Some(Self { name: name.to_owned(), zone: TimeZone::get(name).ok()? })
    }

    /// Its name for people: the text `timezones.name.<zone>` if there is one, or else its place and distance.
    pub fn label(&self, texts: &Texts, at: Timestamp) -> String {
        let own = texts.optional(&format!("timezones.name.{}", self.name), &[]);
        if let Some(own) = own.filter(|own| !own.trim().is_empty()) {
            return own.into_owned();
        }
        let minutes = self.zone.to_offset(at).seconds() / 60;
        if minutes == 0 && self.name == "UTC" {
            return self.name.clone();
        }
        let sign = if minutes < 0 { '-' } else { '+' };
        let (hours, minutes) = (minutes.abs() / 60, minutes.abs() % 60);
        let place = self.name.rsplit('/').next().unwrap_or(&self.name).replace('_', " ");
        match minutes {
            0 => format!("{place}, UTC{sign}{hours}"),
            _ => format!("{place}, UTC{sign}{hours}:{minutes:02}"),
        }
    }

    /// The date and the time there, in words of the language. The zone itself is another text: see [`with_zone`].
    pub fn date_time(&self, texts: &Texts, at: Timestamp) -> String {
        let time = at.to_zoned_datetime(self.zone.clone());
        let months = texts.get("date.months", &[]);
        let month = usize::try_from(time.month() - 1).ok().and_then(|at| months.split('|').nth(at)).unwrap_or_default();
        let (day, year, number) = (time.day().to_string(), time.year().to_string(), time.month().to_string());
        let date = texts.get("date.day", &[&day, month.trim(), &year, &number]);
        let clock = format!("{:02}:{:02}", time.hour(), time.minute());
        texts.get("date.time", &[&date, &clock, ""]).trim().to_owned()
    }
}

/// A time together with its zone, as one text. A realm can have words of its own for that, which count only if they show
/// both: nobody should read a time without knowing where it applies.
pub fn with_zone(texts: &Texts, time: &str, zone: &str) -> String {
    let own = texts.optional("timezones.voterDateTimeZone", &[time, zone]);
    let own = own.filter(|text| text.contains(time) && text.contains(zone));
    let own = own.or_else(|| texts.optional("timezones.defaultVoterDateTimeZone", &[time, zone]));
    own.map_or_else(|| format!("{time} {zone}"), std::borrow::Cow::into_owned)
}

/// When one post takes enrollments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub election: String,
    pub opens: Option<Timestamp>,
    pub closes: Option<Timestamp>,
    /// Of the post: people read there when it opens.
    pub zone: Zone,
    /// All posts close together, which people read in the main zone of the event.
    pub close_zone: Zone,
}

impl Window {
    fn state_at(&self, now: Timestamp) -> State {
        if self.opens.is_some_and(|opens| now < opens) {
            State::Before
        } else if self.closes.is_some_and(|closes| now >= closes) {
            State::Closed
        } else {
            State::Open
        }
    }
}

/// What the realm says about one post: a window, or why it cannot be checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry(pub Result<Window, String>);

impl Entry {
    fn unreadable() -> Self {
        Self(Err(UNREADABLE.to_owned()))
    }

    pub fn state_at(&self, now: Timestamp) -> State {
        self.0.as_ref().map_or(State::NotConfigured, |window| window.state_at(now))
    }

    pub(super) fn read(value: &Value) -> Self {
        #[derive(Deserialize)]
        struct Row {
            problem: Option<String>,
            election_id: Option<String>,
            opens_at: Option<String>,
            closes_at: Option<String>,
            time_zone: Option<String>,
            close_time_zone: Option<String>,
        }
        let Ok(row) = Row::deserialize(value) else { return Self::unreadable() };
        if let Some(problem) = row.problem {
            return Self(Err(problem));
        }
        let window = || {
            let instant = |text: Option<String>| text.map(|text| text.parse::<Timestamp>()).transpose().ok();
            let zone = Zone::of(&row.time_zone?)?;
            Some(Window {
                election: row.election_id?,
                opens: instant(row.opens_at)?,
                closes: instant(row.closes_at)?,
                close_zone: row.close_time_zone.map_or_else(|| Some(zone.clone()), |name| Zone::of(&name))?,
                zone,
            })
        };
        window().map_or_else(Self::unreadable, |window| Self(Ok(window)))
    }
}

/// The windows of all posts of a realm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Windows {
    /// In the order of the attribute. Empty if the realm has none.
    Known(Vec<(String, Entry)>),
    /// The attribute is there, but nobody can read it: no post takes anybody.
    Unreadable,
}

impl Windows {
    pub fn of(realm: &Realm) -> Self {
        let windows = Self::parse(realm.attribute(REALM_ATTRIBUTE));
        if windows == Self::Unreadable {
            tracing::error!(realm = realm.name, "nobody can enroll: the attribute {REALM_ATTRIBUTE} is no object");
        }
        windows
    }

    fn parse(text: Option<&str>) -> Self {
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else { return Self::Known(Vec::new()) };
        let Ok(rows) = serde_json::from_str::<Map<String, Value>>(text) else { return Self::Unreadable };
        Self::Known(rows.iter().map(|(post, value)| (post.clone(), Entry::read(value))).collect())
    }

    pub fn posts(&self) -> &[(String, Entry)] {
        match self {
            Self::Known(posts) => posts,
            Self::Unreadable => &[],
        }
    }

    /// What counts for a post. Nothing, if it has no window: then only the realm decides whether people can register.
    pub fn entry(&self, post: Option<&str>) -> Option<Entry> {
        match self {
            Self::Unreadable => Some(Entry::unreadable()),
            Self::Known(posts) => {
                posts.iter().find(|(name, _)| Some(name.as_str()) == post).map(|(_, one)| one.clone())
            }
        }
    }
}

/// Until when somebody whose enrollment is under review gets an answer: the moment that was noted before, or so many
/// hours from now. Nothing if `hours` is no positive whole number.
pub fn reply_by(noted: Option<&str>, hours: Option<&str>, now: Timestamp) -> Option<Timestamp> {
    if let Some(noted) = noted.and_then(|noted| noted.parse().ok()) {
        return Some(noted);
    }
    let text = hours.map(str::trim).filter(|hours| !hours.is_empty())?;
    let moment = || {
        let hours = text.parse::<i64>().ok().filter(|hours| *hours > 0)?;
        let seconds = now.as_second().checked_add(hours.checked_mul(3600)?)?;
        Timestamp::new(seconds, now.subsec_nanosecond()).ok()
    };
    let moment = moment();
    if moment.is_none() {
        tracing::warn!(hours = text, "the page says no time for the answer: that is no usable number of hours");
    }
    moment
}

/// The moment as people read it at their post, with the zone. Without a window it is in UTC.
pub fn reply_by_text(texts: &Texts, at: Timestamp, entry: Option<&Entry>) -> String {
    let zone = entry.and_then(|entry| entry.0.as_ref().ok()).map_or_else(Zone::utc, |window| window.zone.clone());
    with_zone(texts, &zone.date_time(texts, at), &zone.label(texts, at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn posts() -> Windows {
        let posts = json!({
            "Dubai": {
                "election_id": "official", "election_ids": ["official", "test"], "opens_at": "2028-02-08T20:00:00Z",
                "closes_at": "2028-05-08T10:00:00Z", "time_zone": "Asia/Dubai", "close_time_zone": "Asia/Manila",
            },
            "Canary": {
                "election_id": "e1", "opens_at": "2028-03-01T09:00:00Z", "closes_at": "2028-03-31T18:00:00Z",
                "time_zone": "Atlantic/Canary", "close_time_zone": "Europe/Madrid",
            },
            "Unlimited": {"election_id": "e2", "opens_at": null, "closes_at": null, "time_zone": "UTC"},
            "Old": {"election_id": "e2", "time_zone": "Asia/Dubai"},
            "Ambiguous": {"problem": "ambiguous-post"},
            "Bad time": {"election_id": "e3", "opens_at": "yesterday", "time_zone": "UTC"},
            "Bad zone": {"election_id": "e3", "time_zone": "Mars/Olympus"},
            "Bad close": {"election_id": "e3", "time_zone": "UTC", "close_time_zone": "Mars/Olympus"},
            "No election": {"time_zone": "UTC"},
            "No zone": {"election_id": "e3"},
            "Text": "open",
        });
        Windows::parse(Some(&posts.to_string()))
    }

    fn window(post: &str) -> Window {
        posts().entry(Some(post)).unwrap().0.unwrap()
    }

    #[test]
    fn opens_and_closes_in_time() {
        let table = [
            ("Dubai", "2028-02-08T19:59:59.999Z", State::Before),
            ("Dubai", "2028-02-08T20:00:00Z", State::Open),
            ("Dubai", "2028-05-08T09:59:59Z", State::Open),
            ("Dubai", "2028-05-08T10:00:00Z", State::Closed),
            ("Dubai", "2028-05-08T11:00:00Z", State::Closed),
            ("Canary", "2028-03-01T08:59:59Z", State::Before),
            ("Canary", "2028-03-01T09:00:00Z", State::Open),
            ("Canary", "2028-03-31T18:00:00Z", State::Closed),
            ("Unlimited", "1970-01-01T00:00:00Z", State::Open),
            ("Old", "1970-01-01T00:00:00Z", State::Open),
            ("Ambiguous", "2028-03-01T09:00:00Z", State::NotConfigured),
            ("Bad time", "2028-03-01T09:00:00Z", State::NotConfigured),
            ("Bad zone", "2028-03-01T09:00:00Z", State::NotConfigured),
            ("Bad close", "2028-03-01T09:00:00Z", State::NotConfigured),
            ("No election", "2028-03-01T09:00:00Z", State::NotConfigured),
            ("No zone", "2028-03-01T09:00:00Z", State::NotConfigured),
            ("Text", "2028-03-01T09:00:00Z", State::NotConfigured),
        ];
        for (post, now, state) in table {
            assert_eq!(posts().entry(Some(post)).unwrap().state_at(at(now)), state, "{post} at {now}");
        }
    }

    #[test]
    fn lets_posts_without_a_window_pass_unless_nothing_is_readable() {
        assert_eq!(posts().entry(Some("Unknown")), None);
        assert_eq!(posts().entry(None), None);
        for text in [None, Some(""), Some(" ")] {
            assert_eq!(Windows::parse(text).entry(Some("Dubai")), None);
        }
        for text in ["not json", "[]", "\"text\"", "null"] {
            let windows = Windows::parse(Some(text));
            assert_eq!(windows.entry(Some("Dubai")), Some(Entry::unreadable()), "{text}");
            assert_eq!(windows.entry(None), Some(Entry::unreadable()), "{text}");
        }
    }

    #[test]
    fn closes_in_the_zone_of_the_post_if_there_is_no_other() {
        assert_eq!(window("Old").close_zone.name, "Asia/Dubai");
        assert_eq!(window("Dubai").close_zone.name, "Asia/Manila");
        assert_eq!(window("Dubai").election, "official");
    }

    #[test]
    fn says_times_as_people_read_them_there() {
        let texts = Texts::ours("en");
        let (dubai, canary) = (window("Dubai"), window("Canary"));
        let say = |zone: &Zone, at: Timestamp| (zone.date_time(&texts, at), zone.label(&texts, at));
        let (time, zone) = say(&dubai.zone, dubai.opens.unwrap());
        assert!(time.contains("February 9, 2028") && time.contains("00:00"), "{time}");
        assert_eq!(zone, "Dubai, UTC+4");
        let (time, zone) = say(&dubai.close_zone, dubai.closes.unwrap());
        assert!(time.contains("May 8, 2028") && time.contains("18:00"), "{time}");
        assert_eq!(zone, "Manila, UTC+8");
        // Summer has begun by then.
        let (time, zone) = say(&canary.close_zone, canary.closes.unwrap());
        assert!(time.contains("March 31, 2028") && time.contains("20:00"), "{time}");
        assert_eq!(zone, "Madrid, UTC+2");
        assert_eq!(say(&Zone::of("Asia/Kolkata").unwrap(), canary.closes.unwrap()).1, "Kolkata, UTC+5:30");
        assert_eq!(say(&Zone::of("America/New_York").unwrap(), canary.closes.unwrap()).1, "New York, UTC-4");
        assert_eq!(say(&Zone::utc(), canary.closes.unwrap()).1, "UTC");
    }

    #[test]
    fn answers_in_time() {
        let now = at("2028-03-01T09:00:00Z");
        let table = [
            (None, Some("48"), Some("2028-03-03T09:00:00Z")),
            (None, Some(" 1 "), Some("2028-03-01T10:00:00Z")),
            (Some("2028-03-02T00:00:00Z"), Some("48"), Some("2028-03-02T00:00:00Z")),
            (Some("2028-03-02T00:00:00Z"), None, Some("2028-03-02T00:00:00Z")),
            (Some("soon"), Some("1"), Some("2028-03-01T10:00:00Z")),
            (Some(" "), None, None),
            (None, None, None),
            (None, Some(""), None),
            (None, Some("0"), None),
            (None, Some("-1"), None),
            (None, Some("1.5"), None),
            (None, Some("two"), None),
            (None, Some("9223372036854775807"), None),
            (None, Some("9999999999"), None),
        ];
        for (noted, hours, expected) in table {
            assert_eq!(reply_by(noted, hours, now), expected.map(at), "{noted:?} {hours:?}");
        }
    }

    #[test]
    fn says_when_an_answer_comes() {
        let (texts, moment) = (Texts::ours("en"), at("2028-03-01T20:30:00Z"));
        let text = reply_by_text(&texts, moment, posts().entry(Some("Dubai")).as_ref());
        assert!(text.contains("March 2, 2028") && text.contains("00:30") && text.ends_with("Dubai, UTC+4"), "{text}");
        for entry in [None, posts().entry(Some("Ambiguous"))] {
            let text = reply_by_text(&texts, moment, entry.as_ref());
            assert!(text.contains("20:30") && text.ends_with("UTC"), "{text}");
        }
    }
}
