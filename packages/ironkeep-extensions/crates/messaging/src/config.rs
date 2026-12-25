// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the whole server is told about senders, by its options and its environment.

use crate::{
    channel::Channel,
    harvest::Harvest,
    sender::{Policy, Sender},
    sms::Sms,
};
use ironkeep::ik_core::Realm;
use sequent_common::{
    options::option,
    service::{Account, ServiceTokens},
};
use std::{sync::OnceLock, time::Duration};

static MESSAGING: OnceLock<Messaging> = OnceLock::new();

/// The senders of this server.
#[derive(Debug, Default)]
pub struct Messaging {
    pub harvest: Option<Harvest>,
    pub policy: Policy,
    pub sms: Sms,
}

impl Messaging {
    /// Those of the options. They are read once.
    pub fn get() -> &'static Self {
        MESSAGING.get_or_init(|| Self::read(option, |name| std::env::var(name).ok()))
    }

    /// Takes others instead, for tests. False if somebody has used those of the options before.
    pub fn install(self) -> bool {
        MESSAGING.set(self).is_ok()
    }

    /// The sender of a realm for the channels that this server does not know.
    pub fn sender(&self, realm: &Realm) -> Sender<'_> {
        Sender::choose(self.harvest.as_ref(), self.policy, realm)
    }

    fn read(
        option: impl Fn(&str, Option<&str>, &str) -> Option<String>,
        environment: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let sms = Sms::read(&option, &environment);
        let spi = "message-sender";
        let provider = option(spi, None, "provider").unwrap_or_default();
        let policy = match provider.trim() {
            "" | "auto" => {
                let policy = option(spi, Some("auto"), "policy").or_else(|| environment("MESSAGE_SENDER_POLICY"));
                Policy::parse(policy.as_deref()).unwrap_or_default()
            }
            "harvest" => Policy::HarvestWhenConfigured,
            "default" => Policy::KeycloakOnly,
            other => {
                tracing::warn!(other, "There is no such sender of messages, so this server sends them all");
                Policy::KeycloakOnly
            }
        };
        let of_harvest = |name| option(spi, Some("harvest"), name);
        let base = of_harvest("url").or_else(|| environment("HARVEST_DOMAIN")).unwrap_or_default();
        let channels = of_harvest("channels").map_or_else(|| Channel::APPS.to_vec(), |names| channels(&names));
        let seconds = of_harvest("timeout-seconds").and_then(|text| text.trim().parse().ok());
        let tokens = ServiceTokens::new(Account::from_environment(&environment));
        Self { harvest: Harvest::new(&base, channels, tokens, seconds.map(Duration::from_secs)), policy, sms }
    }
}

fn channels(names: &str) -> Vec<Channel> {
    for name in names.split(',').filter(|name| !name.trim().is_empty() && Channel::parse(name).is_none()) {
        tracing::warn!(name, "The sender of messages is configured for a channel that does not exist");
    }
    Channel::parse_list(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(settings: &[(&str, &str)]) -> Messaging {
        let find = |name: &str| settings.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned());
        let option = |spi: &str, provider: Option<&str>, name: &str| {
            find(&[Some(spi), provider, Some(name)].into_iter().flatten().collect::<Vec<_>>().join("."))
        };
        Messaging::read(option, find)
    }

    #[test]
    fn options_choose_the_sender() {
        let harvest = ("HARVEST_DOMAIN", "harvest:8400");
        let cases: [(&[(&str, &str)], bool, Policy); 8] = [
            (&[], false, Policy::HarvestWhenConfigured),
            (&[harvest], true, Policy::HarvestWhenConfigured),
            (&[harvest, ("MESSAGE_SENDER_POLICY", "KEYCLOAK_ONLY")], true, Policy::KeycloakOnly),
            (
                &[
                    ("MESSAGE_SENDER_POLICY", "KEYCLOAK_ONLY"),
                    ("message-sender.auto.policy", "HARVEST_WHEN_CONFIGURED"),
                ],
                false,
                Policy::HarvestWhenConfigured,
            ),
            (&[("message-sender.auto.policy", "nonsense")], false, Policy::KeycloakOnly),
            (&[harvest, ("message-sender.provider", "default")], true, Policy::KeycloakOnly),
            (
                &[
                    ("message-sender.harvest.url", "http://h"),
                    ("message-sender.provider", "harvest"),
                    ("MESSAGE_SENDER_POLICY", "KEYCLOAK_ONLY"),
                ],
                true,
                Policy::HarvestWhenConfigured,
            ),
            (&[("message-sender.provider", "pigeon")], false, Policy::KeycloakOnly),
        ];
        for (settings, has_harvest, policy) in cases {
            let messaging = read(settings);
            assert_eq!((messaging.harvest.is_some(), messaging.policy), (has_harvest, policy), "{settings:?}");
        }
        let named = read(&[harvest, ("message-sender.harvest.channels", "SMS,fax,viber")]).harvest.unwrap();
        assert_eq!(named.channels(), [Channel::Sms, Channel::Viber]);
        assert_eq!(read(&[harvest]).harvest.unwrap().channels(), Channel::APPS);
    }
}
