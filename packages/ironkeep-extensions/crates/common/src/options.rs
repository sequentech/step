// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The options of the modules, by the names that they have when the modules run in Keycloak.

/// The value of an option `spi-{spi}-{provider}-{name}`, or `spi-{spi}-{name}` without a provider. It comes from the
/// command line, else from the environment.
pub fn option(spi: &str, provider: Option<&str>, name: &str) -> Option<String> {
    let parts: Vec<&str> = ["spi", spi].into_iter().chain(provider).chain([name]).collect();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    find(&parts, &arguments, |name| std::env::var(name).ok())
}

/// Both a dash and two of them are fine between the parts, as in all versions of Keycloak.
fn find(parts: &[&str], arguments: &[String], environment: impl Fn(&str) -> Option<String>) -> Option<String> {
    let names = [parts.join("--"), parts.join("-")];
    let on_the_line = names.iter().find_map(|name| argument(name, arguments));
    let variable = |name: &String| environment(&format!("KC_{}", name.to_uppercase().replace('-', "_")));
    on_the_line.or_else(|| names.iter().find_map(variable)).filter(|value| !value.trim().is_empty())
}

fn argument(name: &str, arguments: &[String]) -> Option<String> {
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let Some(after) = argument.strip_prefix("--").and_then(|text| text.strip_prefix(name)) else { continue };
        if let Some(value) = after.strip_prefix('=') {
            return Some(value.to_owned());
        }
        if after.is_empty() {
            return rest.next().cloned();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_come_from_the_line_and_the_environment() {
        let line = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let parts = ["spi", "sms-sender", "aws", "sender-id"];
        let environment = |name: &str| (name == "KC_SPI_SMS_SENDER_AWS_SENDER_ID").then(|| "Env".to_owned());
        let cases = [
            ("start --spi-sms-sender-aws-sender-id=Line", "Line"),
            ("start --spi-sms-sender--aws--sender-id=Line", "Env"),
            ("start --spi--sms-sender--aws--sender-id=Line", "Line"),
            ("start --spi-sms-sender-aws-sender-id Line", "Line"),
            ("start --spi-sms-sender-aws-sender-id-more=Line", "Env"),
            ("start --spi-sms-sender-aws-sender-id=", "Env"),
        ];
        for (arguments, expected) in cases {
            let found = find(&parts, &line(arguments), environment);
            // What is empty on the line counts as not given at all, but it hides the environment.
            let expected = (!arguments.ends_with('=')).then_some(expected);
            assert_eq!(found.as_deref(), expected, "{arguments}");
        }
    }
}
