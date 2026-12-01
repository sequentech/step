-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- sequentech/meta#15516: changing the Protected actions settings is itself a
-- protected action. Additive; no event is changed by this migration.
-- signing_request also allows 'publish-design' (Publish design, #4582), whose
-- migration lists both actions too, so neither drops the other's whichever
-- merges first. Only signing_request: publish-design has no rule of its own.
ALTER TABLE sequent_backend.signing_rule
    DROP CONSTRAINT signing_rule_action_known,
    ADD CONSTRAINT signing_rule_action_known CHECK (action IN (
        'initialize-voting', 'open-voting', 'close-voting',
        'generate-election-returns', 'generate-reports', 'transmit-results',
        'approve-voter', 'authorize-manual-verification', 'approve-configuration',
        'change-signing-rules', 'key-ceremony', 'tally-key'
    ));
ALTER TABLE sequent_backend.signing_request
    DROP CONSTRAINT signing_request_action_known,
    ADD CONSTRAINT signing_request_action_known CHECK (action IN (
        'initialize-voting', 'open-voting', 'close-voting',
        'generate-election-returns', 'generate-reports', 'transmit-results',
        'approve-voter', 'authorize-manual-verification', 'approve-configuration',
        'change-signing-rules', 'key-ceremony', 'tally-key', 'publish-design'
    ));
