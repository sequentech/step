<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

# The platform's modules for Ironkeep

[Ironkeep](https://github.com/edulix/ironkeep) is an identity server in Rust that speaks the protocols, the Admin API and the
realm files of Keycloak. This folder has what [`../keycloak-extensions`](../keycloak-extensions) has for Keycloak: codes by
message, forgotten passwords, links, enrollment, scans of documents, conditions, events and the look of the pages. Provider
ids, settings, form fields, addresses and environment variables are the same, so a realm works with either server.

Keycloak is still the default everywhere. Ironkeep is there to be tried.

## Layout

An extension is a crate that is compiled into the program, not a file that a server loads.

| Folder | What it has |
|---|---|
| `crates/common` | What more than one of the others needs |
| `crates/messaging` | How codes and notices get to people: mail, SMS, messaging apps |
| `crates/otp` | One-time codes in messages: the login step and the required actions around it |
| `crates/recovery` | Forgotten passwords, passwords with an end, logins by any attribute |
| `crates/links` | Logins by link: smart links, one-time links, the login bridge, accounts of other providers |
| `crates/enrollment` | Voters enroll: windows, the form, the match with the census |
| `crates/scan` | Identity documents and faces, read by a scanner service |
| `crates/conditions` | Conditions, certificates, manual verification, security questions, claims |
| `crates/operations` | Events for the platform, what is never written down, the phone line, trust from an address |
| `crates/theme` | The look of the pages and their texts |
| `server` | The program `sequent-ironkeep`: Ironkeep with all of them |
| `ironkeep` | The source of the server at the commit in `ironkeep.rev`. Not in Git: `./fetch-ironkeep.sh` makes it |

Each crate has a constant `EXTENSION` with what it adds, and a table `src/kinds.tsv` with its kinds of steps, actions and
mappers and their settings. `server/src/lib.rs` lists the crates. This is a Cargo workspace of its own, because the server
needs a newer compiler than the rest of the platform.

## Build and test

You need Rust as in `rust-toolchain.toml`, [cargo-nextest](https://nexte.st), and a PostgreSQL 15 or newer that the tests may
create databases in. The repository of the server is private today, so Git needs an account that can read it.

```sh
cd packages/ironkeep-extensions
./fetch-ironkeep.sh                     # again after each change of ironkeep.rev

export DATABASE_URL=postgres://ironkeep@localhost:5432/postgres
cargo nextest run -p sequent-otp        # the tests of one crate
cargo nextest run --workspace
cargo clippy --workspace --all-targets  # without warnings
cargo fmt --all

cargo run -p sequent-ironkeep -- start-dev
```

The image takes the place of the one from `Dockerfile.keycloak`. It has the same user (1000), ports (8080, 8443, 9000),
paths (`/opt/keycloak/bin/kc.sh`, `/opt/keycloak/data/import`) and `KC_` variables:

```sh
# from the root of the repository
packages/ironkeep-extensions/fetch-ironkeep.sh
docker build -f packages/Dockerfile.ironkeep -t sequentech.local/ironkeep \
    --build-context ironkeep=packages/ironkeep-extensions/ironkeep packages
```

To run it in the devcontainer in place of Keycloak, see
[Ironkeep in place of Keycloak](../../docs/docusaurus/docs/07-developers/06-keycloak/ironkeep.md).

The workflow `ironkeep-extensions.yml` runs these checks for pull requests. While it cannot read the source of the server, it
says so in a warning and tests nothing: run them yourself then.

## Where each provider went

`server/tests/providers.rs` compares these tables with the Java factories, with the files that they name and with what the
program registers. A provider that is new in `../keycloak-extensions` fails that test until it has a row here.
"None yet." instead of tests means that the code is there and that no test asks for this provider by its id.

<!-- providers: compared with the code by server/tests/providers.rs -->

| Module for Keycloak | What | Provider id | Java class | Here | Tests |
|---|---|---|---|---|---|
| `action-token-login-bridge` | ActionTokenHandler | `smart-link` | `LoginBridgeActionTokenHandlerFactory` | `crates/links/src/bridge.rs`, `crates/links/src/smart_link.rs` | `crates/links/tests/api/smart_link.rs` |
| `aws-ses-email-sender-provider` | EmailSender | `aws-ses` | `AwsSesEmailSenderProviderFactory` | `crates/messaging/src/aws/ses.rs` | `crates/messaging/tests/api/carriers.rs` |
| `conditional-authenticators` | ActionTokenHandler | `manual-verification-token` | `ManualVerificationTokenHandler` | `crates/conditions/src/manual/link.rs`, `crates/conditions/src/manual/platform.rs` | `crates/conditions/src/manual/link.rs`, `crates/conditions/src/manual/platform.rs`, `crates/conditions/tests/api/manual.rs` |
| `conditional-authenticators` | Authenticator | `add-user-attribute` | `AddUserAttribute` | `crates/conditions/src/accounts.rs` | `crates/conditions/tests/api/flows.rs` |
| `conditional-authenticators` | Authenticator | `conditional-auth-note` | `ConditionalAuthNoteAuthenticatorFactory` | `crates/conditions/src/conditions.rs` | `crates/conditions/src/conditions.rs`, `crates/conditions/tests/api/flows.rs`, `crates/conditions/tests/api/x509.rs` |
| `conditional-authenticators` | Authenticator | `conditional-client` | `ConditionalClientAuthenticatorFactory` | `crates/conditions/src/conditions.rs` | `crates/conditions/src/conditions.rs`, `crates/conditions/tests/api/support.rs`, `crates/conditions/tests/api/flows.rs` |
| `conditional-authenticators` | Authenticator | `conditional-email-verified` | `ConditionalEmailVerified` | `crates/conditions/src/conditions.rs` | `crates/conditions/src/conditions.rs`, `crates/conditions/tests/api/flows.rs` |
| `conditional-authenticators` | Authenticator | `conditional-user-attr` | `ConditionalHasUserAttributeAuthenticatorFactory` | `crates/conditions/src/conditions.rs` | `crates/conditions/src/conditions.rs`, `crates/conditions/tests/api/flows.rs` |
| `conditional-authenticators` | Authenticator | `manual-verification-config` | `ManualVerificationConfigAuthenticator` | `crates/conditions/src/manual.rs` | `crates/conditions/tests/api/manual.rs` |
| `conditional-authenticators` | Authenticator | `redirect-to-register` | `RedirectToRegisterAuthenticator` | `crates/conditions/src/accounts.rs` | `crates/conditions/tests/api/flows.rs` |
| `conditional-authenticators` | Authenticator | `remove-user-attribute` | `RemoveUserAttribute` | `crates/conditions/src/accounts.rs` | `crates/conditions/tests/api/flows.rs` |
| `conditional-authenticators` | Authenticator | `require-passkey-registration` | `RequirePasskeyRegistration` | `crates/conditions/src/accounts.rs` | `crates/conditions/tests/api/flows.rs` |
| `conditional-authenticators` | Authenticator | `x509-cert-classifier` | `X509CertClassifierAuthenticatorFactory` | `crates/conditions/src/x509.rs` | `crates/conditions/src/x509.rs`, `crates/conditions/tests/api/x509.rs` |
| `conditional-authenticators` | Authenticator | `x509-user-resolution` | `X509UserResolutionAuthenticatorFactory` | `crates/conditions/src/x509.rs` | `crates/conditions/src/x509.rs`, `crates/conditions/tests/api/x509.rs`, `server/tests/certificates.rs` |
| `conditional-authenticators` | ProtocolMapper | `authorized-elections-oidc-usermodel-attribute-mapper` | `AuthorizedElectionsUserAttributeMapper` | `crates/conditions/src/claims/elections.rs`, `crates/conditions/src/claims/platform.rs` | `crates/conditions/src/claims/elections.rs`, `crates/conditions/tests/api/claims.rs` |
| `conditional-authenticators` | ProtocolMapper | `hasura-multivalued-oidc-usermodel-attribute-mapper` | `HasuraMultivaluedUserAttributeMapper` | `crates/conditions/src/claims.rs` | `crates/conditions/src/claims.rs`, `crates/conditions/tests/api/claims.rs` |
| `conditional-authenticators` | RealmResource | `manual-verification` | `ManualVerificationProviderFactory` | `crates/conditions/src/manual/endpoint.rs`, `crates/conditions/src/manual/staff.rs`, `crates/conditions/src/manual/address.rs`, `crates/conditions/src/manual/platform.rs` | `crates/conditions/src/manual/address.rs`, `crates/conditions/src/manual/platform.rs`, `crates/conditions/tests/api/manual.rs` |
| `custom-event-listener` | EventListener | `custom-event-listener` | `CustomEventListenerProviderFactory` | `crates/operations/src/listener.rs` | `crates/operations/src/listener.rs` |
| `custom-event-listener` | EventStore | `sequent-privacy` | `PrivacyEventStoreProviderFactory` | `crates/operations/src/privacy.rs` | `crates/operations/tests/privacy.rs` |
| `custom-event-listener` | UserSession | `sequent-privacy` | `PrivacyUserSessionProviderFactory` | `crates/operations/src/privacy.rs` | `crates/operations/tests/privacy.rs` |
| `dummy-email-sender-provider` | EmailSender | `dummy` | `DummyEmailSenderProviderFactory` | `crates/messaging/src/carriers.rs` | `crates/messaging/tests/api/carriers.rs` |
| `idp-linking-authenticator` | Authenticator | `idp-linking-authenticator` | `CustomAttributeIdpLinkingAuthenticatorFactory` | `crates/links/src/idp_linking.rs` | `crates/links/src/idp_linking.rs`, `crates/links/tests/api/idp_linking.rs` |
| `ivr-config-provider` | RealmResource | `ivr-config` | `IvrConfigResourceProviderFactory` | `crates/operations/src/ivr.rs` | `crates/operations/src/ivr.rs`, `crates/operations/tests/server.rs` |
| `message-otp-authenticator` | ActionTokenHandler | `otl-action-token` | `OTLActionTokenHandler` | `crates/links/src/one_time.rs` | `crates/links/src/one_time.rs` |
| `message-otp-authenticator` | Authenticator | `expiry-username-password-form` | `UsernamePasswordFormWithExpiry` | `crates/recovery/src/expiry.rs` | `crates/recovery/src/expiry.rs`, `crates/recovery/tests/api/expiry.rs`, `crates/recovery/tests/api/sending.rs` |
| `message-otp-authenticator` | Authenticator | `forgot-password-choose-user` | `ChooseUser` | `crates/recovery/src/choose_user.rs` | `crates/recovery/tests/api/forgotten.rs`, `crates/recovery/tests/api/sending.rs` |
| `message-otp-authenticator` | Authenticator | `forgot-password-send-new-password` | `SendNewPassword` | `crates/recovery/src/temporary_password.rs` | `crates/recovery/src/temporary_password.rs`, `crates/recovery/tests/api/forgotten.rs`, `crates/recovery/tests/api/sending.rs` |
| `message-otp-authenticator` | Authenticator | `message-otp-authenticator` | `MessageOTPAuthenticatorFactory` | `crates/otp/src/step.rs`, `crates/otp/src/messenger.rs` | `crates/otp/tests/api/step.rs`, `crates/otp/tests/api/messenger.rs` |
| `message-otp-authenticator` | Authenticator | `multi-attribute-password-direct` | `MultiAttributePasswordDirectGrantAuthenticator` | `crates/recovery/src/multi_attribute.rs` | `crates/recovery/src/multi_attribute.rs`, `crates/recovery/tests/api/attributes.rs` |
| `message-otp-authenticator` | Authenticator | `multi-attribute-password-form` | `MultiAttributePasswordAuthenticator` | `crates/recovery/src/multi_attribute.rs` | `crates/recovery/src/multi_attribute.rs`, `crates/recovery/tests/api/attributes.rs` |
| `message-otp-authenticator` | Authenticator | `reset-credential-notification` | `ResetCredentialNotification` | `crates/recovery/src/reset_link.rs` | `crates/recovery/tests/api/forgotten.rs`, `crates/recovery/tests/api/sending.rs` |
| `message-otp-authenticator` | Authenticator | `reset-message-otp` | `ResetMessageOTP` | `crates/otp/src/reset.rs` | `crates/otp/tests/api/reset.rs` |
| `message-otp-authenticator` | Authenticator | `reset-otp-sequent` | `ResetOTP` | `crates/otp/src/reset.rs` | `crates/otp/tests/api/reset.rs` |
| `message-otp-authenticator` | Authenticator | `sequent-trustee-runner-password` | `TrusteeRunnerPassword` | `crates/otp/src/trustee.rs` | `crates/otp/tests/api/trustee.rs` |
| `message-otp-authenticator` | Authenticator | `smart-link` | `SmartLinkAuthenticatorFactory` | `crates/links/src/smart_link.rs` | `crates/links/tests/api/smart_link.rs` |
| `message-otp-authenticator` | MessageSender | `auto` | `AutoMessageSenderProviderFactory` | `crates/messaging/src/config.rs`, `crates/messaging/src/sender.rs` | `crates/messaging/src/config.rs`, `crates/messaging/src/sender.rs` |
| `message-otp-authenticator` | MessageSender | `default` | `DefaultMessageSenderProviderFactory` | `crates/messaging/src/config.rs`, `crates/messaging/src/sender.rs` | `crates/messaging/src/config.rs` |
| `message-otp-authenticator` | MessageSender | `harvest` | `HarvestMessageSenderProviderFactory` | `crates/messaging/src/config.rs`, `crates/messaging/src/harvest.rs` | `crates/messaging/src/config.rs`, `crates/messaging/src/harvest.rs` |
| `message-otp-authenticator` | RealmResource | `messaging-channels` | `MessagingChannelsResource` | `crates/messaging/src/routes.rs` | `crates/messaging/tests/api/channels.rs` |
| `message-otp-authenticator` | RealmResource | `redirect-provider` | `SamlRedirectProviderFactory` | `crates/links/src/redirect.rs` | `crates/links/src/redirect.rs`, `crates/links/tests/api/redirect.rs` |
| `message-otp-authenticator` | RequiredAction | `email-otp-ra` | `ResetEmailOTPRequiredAction` | `crates/otp/src/actions.rs` | `crates/otp/tests/api/actions.rs` |
| `message-otp-authenticator` | RequiredAction | `message-channel-ra` | `ResetMessagingAppOTPRequiredAction` | `crates/otp/src/contact.rs` | `crates/otp/tests/api/contact.rs` |
| `message-otp-authenticator` | RequiredAction | `message-otp-ra` | `ResetMessageOTPRequiredActionFactory` | `crates/otp/src/actions.rs` | `crates/otp/tests/api/confirm.rs` |
| `message-otp-authenticator` | RequiredAction | `messaging-app-otp-ra` | `LegacyMessagingAppOTPRequiredAction` | `crates/otp/src/contact.rs` | `crates/otp/tests/api/confirm.rs` |
| `message-otp-authenticator` | RequiredAction | `mfa-method-selector` | `MFAMethodSelector` | `crates/otp/src/selector.rs` | `crates/otp/tests/api/actions.rs` |
| `message-otp-authenticator` | RequiredAction | `mobile-otp-ra` | `ResetMobileOTPRequiredAction` | `crates/otp/src/actions.rs` | `crates/otp/tests/api/actions.rs` |
| `message-otp-authenticator` | RequiredAction | `verify-email-otp-ra` | `VerifyOTPEmailRequiredAction` | `crates/otp/src/actions.rs` | `crates/otp/tests/api/confirm.rs` |
| `message-otp-authenticator` | SmsSender | `aws` | `AwsSmsSenderProviderFactory` | `crates/messaging/src/sms.rs`, `crates/messaging/src/aws/sns.rs` | `crates/messaging/src/aws/sns.rs` |
| `message-otp-authenticator` | SmsSender | `dummy` | `DummySmsSenderProviderFactory` | `crates/messaging/src/sms.rs` | `crates/messaging/src/sms.rs` |
| `message-otp-authenticator` | SmsSender | `twilio-verify` | `TwilioVerifySenderProviderFactory` | `crates/messaging/src/sms.rs` | `crates/messaging/src/sms.rs` |
| `scanovate-authenticator` | Authenticator | `scanovate-authenticator` | `ScanovateAuthenticatorFactory` | `crates/scan/src/step.rs` | `crates/scan/src/step.rs`, `crates/scan/tests/api/main.rs` |
| `scanovate-authenticator` | RealmResource | `identity-verification` | `IdentityVerificationResourceFactory` | `crates/scan/src/routes.rs` | `crates/scan/tests/api/main.rs` |
| `security-question-authenticator` | Authenticator | `security-question-authenticator` | `SecurityQuestionAuthenticatorFactory` | `crates/conditions/src/security_question.rs` | `crates/conditions/src/security_question.rs`, `crates/conditions/tests/api/flows.rs` |
| `security-question-authenticator` | RequiredAction | `security-question-ra` | `SecurityQuestionRequiredActionFactory` | `crates/conditions/src/security_question.rs` | `crates/conditions/src/security_question.rs`, `crates/conditions/tests/api/flows.rs` |
| `url-truststore-provider` | Truststore | `url` | `UrlTruststoreProviderFactory` | `crates/operations/src/trust.rs` | `crates/operations/src/trust.rs` |
| `voter-enrollment` | Authenticator | `lookup-and-update-user` | `LookupAndUpdateUser` | `crates/enrollment/src/census/step.rs` | `crates/enrollment/tests/api/main.rs` |
| `voter-enrollment` | Authenticator | `show-finish-and-restart-flow` | `ShowFinishAndRestartFlow` | `crates/enrollment/src/form/steps.rs` | `crates/enrollment/tests/api/main.rs` |
| `voter-enrollment` | FormAction | `deferred-registration-user-creation` | `DeferredRegistrationUserCreation` | `crates/enrollment/src/form/deferred.rs` | `crates/enrollment/tests/api/main.rs` |
| `voter-enrollment` | FormAction | `enrollment-window-check` | `EnrollmentWindowCheck` | `crates/enrollment/src/form/window_check.rs`, `crates/enrollment/src/form/windows.rs` | `crates/enrollment/src/form/window_check.rs`, `crates/enrollment/src/form/windows.rs`, `crates/enrollment/tests/api/main.rs` |
| `voter-enrollment` | FormAction | `login-hint-registration-prefill` | `LoginHintRegistrationPrefill` | `crates/enrollment/src/form/hints.rs` | `crates/enrollment/src/form/hints.rs`, `crates/enrollment/tests/api/main.rs` |

Left out, and why:

| Module for Keycloak | What | Provider id | Java class | Why |
|---|---|---|---|---|
| `message-otp-authenticator` | Spi | `messageSender` | `MessageSenderSpi` | The interface that Java finds the senders by, no provider. Its options `--spi-message-sender--..` stay the same, and `crates/messaging` reads them. |
| `message-otp-authenticator` | Spi | `smsSender` | `SmsSenderSpi` | The interface that Java finds the senders by, no provider. Its options `--spi-sms-sender--..` stay the same, and `crates/messaging` reads them. |

<!-- end of providers -->

## Configuration

Options of the server are those of Keycloak: on the command line (`--http-port`), in the environment (`KC_HTTP_PORT`) or in
`conf/keycloak.conf`. `kc.sh start --help` lists them, and the guide `docs/operations.md` of Ironkeep explains them. One is
new: `start` needs a master key, which encrypts the secrets in the database.

| Variable | |
|---|---|
| `IK_MASTER_KEY` or `IK_MASTER_KEY_FILE` | From `kc.sh generate-key`. Keep a copy apart from the backups of the database: without it they are worthless. `start-dev` does without |

The modules read the same variables as those for Keycloak:

| Variable | What it is for |
|---|---|
| `HARVEST_DOMAIN` | Where Harvest answers: messages, enrollment, manual verification, certificate authorities, sign-in records |
| `KEYCLOAK_URL`, `KEYCLOAK_CLIENT_ID`, `KEYCLOAK_CLIENT_SECRET` | The service account that asks Harvest |
| `MANUAL_VERIFICATION_KEYCLOAK_PUBLIC_URL` | The address in links for manual verification, if it is not that of the request |
| `HASURA_ENDPOINT` | Where the claim with the authorized elections comes from |
| `MASTER_SECRET` | The key of attributes that are stored encrypted, the same as for Harvest and Windmill |
| `MESSAGE_SENDER_POLICY` | How `auto` chooses between Harvest and the senders of the server |
| `TWILIO_ACCOUNT_SID`, `TWILIO_AUTH_TOKEN`, `TWILIO_SERVICE_SID` | The SMS sender `twilio-verify` |
| `AWS_REGION`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and the others that the tools of AWS know | The senders `aws-ses` and `aws`. Roles of web identities, containers and machines work too |
| `VIZ_OCR_URL`, `VIZ_OCR_TIMEOUT_MS`, `VIZ_OCR_ENABLED` | The service that reads the printed side of passports |
| `QUEUE_DB__HOST`, `..__PORT`, `..__DBNAME`, `..__USER`, `..__PASSWORD`, `QUEUE_DB_CA_PATH`, `ENV_SLUG`, `ELECTORAL_LOG_TASK` | The queue for the electoral log. The server does not start without it if a realm has the listener `custom-event-listener` |
| `ELECTORAL_LOG_PUBLISH_FAILURE_POLICY` | `fail-request`: events wait in the database of the server until the queue takes them, and a request whose event cannot be written down there fails. `log-and-continue`: what the queue does not take at once goes to the log of the server, and while the queue does not answer it is asked again every ten seconds |
| `APP_RELEASE`, `APP_VERSION`, `APP_HASH` | The version on the login pages |

And the same options, here as on the command line:

| Option | What it is for |
|---|---|
| `--spi-email-sender--provider` | `default`, `aws-ses` or `dummy`, which writes mails to the log |
| `--spi-sms-sender--provider` | `aws`, `twilio-verify` or `dummy` |
| `--spi-sms-sender--aws--sender-id`, `--spi-sms-sender--aws--origination-number` | Who an SMS comes from |
| `--spi-message-sender--provider` | `default`, `harvest` or `auto` |
| `--spi-message-sender--auto--policy` | As `MESSAGE_SENDER_POLICY` |
| `--spi-message-sender--harvest--url`, `..--channels`, `..--timeout-seconds` | How to reach Harvest, and for which channels |
| `--spi-x509cert-lookup--provider` | `nginx` if a proxy ends the connections and tells the certificates of people in a header, and nothing but this proxy reaches the server. Without it they come from the connection itself, see `--https-client-auth` |
| `--spi-x509cert-lookup--nginx--ssl-client-cert` | This header, `ssl-client-cert` by default. The certificates in it are always checked again, so `..--trust-proxy-verification` has no effect |
| `--spi-truststore--provider` | `file` or `url` |
| `--spi-truststore--url--url`, `..--refresh-interval-seconds`, `..--hostname-verification-policy` | Certificate authorities from an address, in addition to those of the system. The names of servers are always checked |

## Limits

- **The database is not Keycloak's.** Ironkeep has tables of its own. Harvest, Windmill, `step-cli` and some reports read the
  tables of Keycloak directly (`KEYCLOAK_DB__*`, such as `user_entity`): lists of voters, imports of voters, reports and
  counters do not work with Ironkeep until they ask the Admin API or something like it. The same goes for the document of a
  manual verification: Windmill needs that database to make it, and looks up the area of the voter there if signatures are
  required or if the staff is limited to Posts. Logins, the Admin API and tokens do not depend on it.
- Nothing moves the users of a Keycloak over by itself: export its realms with `kc.sh export`, and import the files.
- There is no `kcadm.sh` in the image. Scripts that run it inside of the container have to use the Admin API.
- `--features`, `-D..` and options for the cache or the Java machine have no effect. The server names them in a warning when it
  starts.
- FreeMarker themes and the React themes of `../keycloak-ui` are not read. `crates/theme` has the look and the texts instead.
- `idp-linking-authenticator` compares addresses that the provider calls verified (`email_verified`). For a provider that does
  not send this claim, set `idp-claim` to `sub` and fill the attribute with the ids of the accounts.
- `add-user-attribute` writes the value in its settings. The module for Keycloak always writes the name of the attribute, which
  is what this one does without a value: look at realms that have both before they move.
- In the realm of an election event only the authorities that Harvest names for this event vouch for certificates. In other
  realms those of the server do. Without `HARVEST_DOMAIN`, realms of events have those of `--spi-truststore--url--url`, or none.
- `x509-user-resolution` asks nobody whether a certificate was revoked. If `crl-checking-enabled`, `crldp-checking-enabled` or
  `ocsp-checking-enabled` is on, nobody gets past the step, and the log names the setting. The dates of certificates always
  count, whatever `timestamp-validation-enabled` says.
- Whoever wants to change how they get their codes (`message-channel-ra`, `email-otp-ra`, `mobile-otp-ra`) in an application that
  they have logged in to before first proves again who they are, as far as the levels of the login flow go.
- `message-otp-authenticator` sends codes by Messenger only where its page names the contact (`code-page-disclosure` is `NAMED`,
  or somebody enrolls). On a neutral page whoever has Messenger gets no code. The page has a link to the chat and a button that
  asks how far it got, but no QR code, and it does not ask by itself. `message-channel-ra` does not offer Messenger.
- `code-progress-policy` counts the codes of a login only on pages that name the contact.
- After a login with a temporary password from the page for forgotten passwords, people choose a password of their own.
- A one-time link that is opened in another browser than the one that asked for it shows a page with the button "Continue" first.
- [Logins with OpenID for Verifiable Presentations](../../docs/docusaurus/docs/07-developers/06-keycloak/oid4vp_testing_guide.md)
  come from somebody else's module for Keycloak, and are not here.
