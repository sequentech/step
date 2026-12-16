-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- Spell out the implicit real-provider choice when a messaging account
-- switches destinations. Keep the audit format and old stored senders.
ALTER FUNCTION sequent_backend.audit_changes(text, jsonb, jsonb)
    RENAME TO audit_changes_without_provider_defaults;

CREATE FUNCTION sequent_backend.audit_changes(path text, old_value jsonb, new_value jsonb)
RETURNS jsonb
LANGUAGE plpgsql
IMMUTABLE
AS $$
BEGIN
    IF path = 'sender'
        AND old_value ->> 'provider' = new_value ->> 'provider'
        AND new_value ->> 'provider' IN (
            'AWS_SES', 'AWS_SNS', 'WHATSAPP_CLOUD_API', 'MESSENGER_SEND_API',
            'VIBER_INFOBIP', 'WHATSAPP_INFOBIP'
        )
        AND COALESCE(old_value ->> 'provider_endpoint', 'PROVIDER')
            <> COALESCE(new_value ->> 'provider_endpoint', 'PROVIDER')
    THEN
        old_value := jsonb_set(old_value, '{provider_endpoint}',
            to_jsonb(COALESCE(old_value ->> 'provider_endpoint', 'PROVIDER')));
        new_value := jsonb_set(new_value, '{provider_endpoint}',
            to_jsonb(COALESCE(new_value ->> 'provider_endpoint', 'PROVIDER')));
    END IF;
    RETURN sequent_backend.audit_changes_without_provider_defaults(path, old_value, new_value);
END;
$$;
