# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

FROM quay.io/keycloak/keycloak:26.8.3@sha256:d4b6ba7b426d96b94d4b47d631d6eaa435c86a4857785491522aec92c51bc222

COPY --chown=keycloak:keycloak \
    action-token-login-bridge/target/sequent.action-token-login-bridge.jar \
    message-otp-authenticator/target/sequent.message-otp-authenticator.jar \
    custom-event-listener/target/sequent.custom-event-listener.jar \
    /opt/keycloak/providers/

RUN mkdir -p /opt/keycloak/data/import && /opt/keycloak/bin/kc.sh build --db=postgres

ENTRYPOINT ["/opt/keycloak/bin/kc.sh"]
