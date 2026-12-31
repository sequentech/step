# SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

FROM quay.io/keycloak/keycloak:26.8.3@sha256:d4b6ba7b426d96b94d4b47d631d6eaa435c86a4857785491522aec92c51bc222

COPY --chown=keycloak:keycloak \
    action-token-login-bridge/target/sequent.action-token-login-bridge.jar \
    conditional-authenticators/target/sequent.conditional-authenticators.jar \
    harvest-endpoint/target/sequent.harvest-endpoint.jar \
    message-otp-authenticator/target/sequent.message-otp-authenticator.jar \
    voter-enrollment/target/sequent.voter-enrollment.jar \
    /opt/keycloak/providers/

RUN /opt/keycloak/bin/kc.sh build

ENTRYPOINT ["/opt/keycloak/bin/kc.sh"]
