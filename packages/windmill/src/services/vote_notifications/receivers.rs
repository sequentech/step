// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The endpoints that notifications can be sent to. Whoever configures a
//! tenant names its endpoint, and the requests leave from inside the
//! platform's network, where they could reach services that nobody else can.
//!
//! So an endpoint is an `https` URL of a host outside that network. The URL
//! is checked when settings that turn notifications on are saved and before
//! each notification. The address of a host's name is checked each time it is
//! resolved to connect to it, because the name can be given another one.

use anyhow::{bail, Context, Result};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{ClientBuilder, Url};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use strum_macros::{Display, EnumString};
use tokio::net::lookup_host;

/// The environment variable that says which endpoints are allowed.
pub(super) const RECEIVERS_ENV: &str = "VOTE_NOTIFICATION_RECEIVERS";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Display, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub(super) enum Receivers {
    /// `https` endpoints outside the platform's network.
    #[default]
    Public,
    /// Any endpoint, for development and for receivers that are in the
    /// platform's network.
    Any,
}

impl Receivers {
    /// The endpoints this deployment allows: the public ones unless
    /// [`RECEIVERS_ENV`] says otherwise.
    pub(super) fn allowed() -> Self {
        std::env::var(RECEIVERS_ENV)
            .ok()
            .and_then(|receivers| receivers.parse().ok())
            .unwrap_or_default()
    }

    /// Refuses the URL of an endpoint that is not allowed. The error does not
    /// quote it.
    pub(super) fn check(self, endpoint: &str) -> Result<()> {
        let url = Url::parse(endpoint).context("It is not a URL")?;
        match (self, url.scheme()) {
            (_, "https") | (Self::Any, "http") => {}
            _ => bail!("It is not an https URL"),
        }
        let host = url.host_str().unwrap_or_default();
        let address = host.trim_matches(['[', ']']).parse::<IpAddr>();
        if self == Self::Public && address.is_ok_and(|address| !is_public(address)) {
            bail!("Its address is not a public one");
        }
        Ok(())
    }

    /// The client of `builder`, limited to connections to these endpoints. A
    /// proxy would connect to any, so none is used.
    pub(super) fn limit(self, builder: ClientBuilder) -> ClientBuilder {
        match self {
            Self::Public => builder.no_proxy().dns_resolver(Arc::new(PublicAddresses)),
            Self::Any => builder,
        }
    }
}

/// Resolves a name as the system does, without the addresses that are not
/// public.
struct PublicAddresses;

impl Resolve for PublicAddresses {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            // The connection uses the port of the URL, not this one.
            let public: Vec<SocketAddr> = lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| is_public(address.ip()))
                .collect();
            if public.is_empty() {
                return Err("The endpoint has no public address".into());
            }
            let addresses: Addrs = Box::new(public.into_iter());
            Ok(addresses)
        })
    }
}

/// The IPv4 networks that are not public, with the length of their prefix:
/// those of the IANA registry of special-purpose addresses, multicast, and
/// one that Google Kubernetes Engine uses for the services of a cluster.
const NOT_PUBLIC_V4: [(Ipv4Addr, u32); 16] = [
    (Ipv4Addr::new(0, 0, 0, 0), 8),
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(34, 118, 224, 0), 20),
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 0, 0, 0), 24),
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    (Ipv4Addr::new(192, 88, 99, 0), 24),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    (Ipv4Addr::new(240, 0, 0, 0), 4),
];

/// The IPv6 network of the public addresses, and those in it that are not:
/// protocol assignments, documentation, and 6to4, which holds IPv4 ones.
const PUBLIC_V6: (Ipv6Addr, u32) = (Ipv6Addr::new(0x2000, 0, 0, 0, 0, 0, 0, 0), 3);
const NOT_PUBLIC_V6: [(Ipv6Addr, u32); 4] = [
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 23),
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
    (Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0), 20),
];

fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(address) => !NOT_PUBLIC_V4.iter().any(|(network, prefix)| {
            (address.to_bits() ^ network.to_bits()).leading_zeros() >= *prefix
        }),
        IpAddr::V6(address) => {
            let is_in = |(network, prefix): &(Ipv6Addr, u32)| {
                (address.to_bits() ^ network.to_bits()).leading_zeros() >= *prefix
            };
            is_in(&PUBLIC_V6) && !NOT_PUBLIC_V6.iter().any(is_in)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::{Client, Proxy};
    use std::time::Duration;
    use tokio::net::TcpListener;

    #[test]
    fn only_addresses_of_the_internet_are_public() {
        for public in [
            "8.8.8.8",
            "9.255.255.255",
            "11.0.0.0",
            "34.118.223.255",
            "34.118.240.0",
            "100.63.255.255",
            "100.128.0.0",
            "172.15.255.255",
            "172.32.0.0",
            "192.0.1.0",
            "192.167.255.255",
            "198.17.255.255",
            "198.20.0.0",
            "223.255.255.255",
            "2001:200::1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
        for not_public in [
            "0.0.0.0",
            "10.0.0.1",
            "34.118.224.1",
            "34.118.239.255",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.1",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.19.255.255",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "fc00::1",
            "fd00:ec2::254",
            "fe80::1",
            "ff02::1",
            "2001::1",
            "2001:db8::1",
            "2002:a00:1::1",
            "3fff::1",
        ] {
            assert!(!is_public(not_public.parse().unwrap()), "{not_public}");
        }
    }

    #[test]
    fn an_endpoint_is_an_https_url_outside_the_network_unless_any_is_allowed() {
        // Also with a port and an address of its own, as some receivers have.
        for public in [
            "https://receiver.example/v1?a=b",
            "https://8.8.8.8:8443/notifications",
            "https://[2606:4700:4700::1111]/",
        ] {
            assert!(Receivers::Public.check(public).is_ok(), "{public}");
            assert!(Receivers::Any.check(public).is_ok(), "{public}");
        }
        for internal in [
            "http://receiver.example/",
            "http://8.8.8.8/",
            "https://10.0.0.1/",
            "https://127.0.0.1:8080/",
            "https://[::1]/",
            "https://[::ffff:169.254.169.254]/",
            // Other ways to write 127.0.0.1.
            "https://2130706433/",
            "https://0x7f.1/",
        ] {
            assert!(Receivers::Public.check(internal).is_err(), "{internal}");
            assert!(Receivers::Any.check(internal).is_ok(), "{internal}");
        }
        for wrong in ["", "receiver.example", "ftp://receiver.example/"] {
            for receivers in [Receivers::Public, Receivers::Any] {
                let error = receivers.check(wrong).unwrap_err();
                assert!(!format!("{error:#}").contains("receiver"), "{error:#}");
            }
        }
    }

    #[test]
    fn a_deployment_allows_only_public_endpoints_unless_it_says_otherwise() {
        assert_eq!(Receivers::default(), Receivers::Public);
        assert_eq!("any".parse(), Ok(Receivers::Any));
        assert_eq!("public".parse(), Ok(Receivers::Public));
        assert!("Any".parse::<Receivers>().is_err());
    }

    /// Its address is checked when the connection is made, and no proxy makes
    /// it instead.
    #[tokio::test]
    async fn a_name_of_an_address_inside_the_network_is_not_connected_to() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let url = format!("https://localhost:{}/", address.port());
        assert!(Receivers::Public.check(&url).is_ok());

        let direct = || Client::builder().timeout(Duration::from_secs(5));
        let proxied = || direct().proxy(Proxy::all(format!("http://{address}")).unwrap());
        for builder in [direct(), proxied()] {
            let client = Receivers::Public.limit(builder).build().unwrap();
            let error = client.post(&url).send().await.unwrap_err();
            let error = format!("{:#}", anyhow::Error::from(error));
            assert!(error.contains("no public address"), "{error}");
        }

        // Without the limit both connect.
        for builder in [direct(), proxied()] {
            let client = Receivers::Any.limit(builder).build().unwrap();
            tokio::select! {
                accepted = listener.accept() => assert!(accepted.is_ok()),
                outcome = client.post(&url).send() => panic!("{outcome:?}"),
            }
        }
    }
}
