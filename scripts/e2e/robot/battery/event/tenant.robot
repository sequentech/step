# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The tenant record keeps each tenant setting: a persistence contract through the
...              product's own permission layer. The tenant administrator's own token (not the Hasura
...              admin secret) sends the update the admin portal's Settings screens send, Hasura applies
...              the admin-user role's update permission, and the case checks that exactly one row was
...              updated and reads the row back as the same administrator; it fails if the column or the
...              permission is missing. Those cases do not show any screen or service using the value. The
...              log time zone cases at the end do: they export the tenant log and read the time zone
...              the export's manifest names. The log time zone is an OVCS tenant setting
...              (product:ovcs); the Google API key object is a release 10.1 one
...              (product:release-10.1). The teardown restores the tenant. Settings with an admin
...              portal form are also driven in the browser in ../admin/tenant-settings-forms.robot.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Restore the tenant settings
Test Template    The tenant setting is saved
Test Timeout     8 minutes
Test Tags        lane-stack    admin-authoring    layer:admin-authoring

*** Keywords ***
The tenant setting is saved
    [Arguments]    ${column}    ${setting}    ${value}
    When the tenant administrator saves the tenant ${column} setting "${setting}" as ${value}
    Then the stored tenant ${column} setting "${setting}" should be ${value}

*** Test Cases ***    COLUMN    SETTING    VALUE
The stored tenant keeps text messages enabled
    [Tags]    scope:tenant.settings
    settings    sms    true
The stored tenant keeps text messages disabled
    [Tags]    scope:tenant.settings
    settings    sms    false
The stored tenant keeps email enabled
    [Tags]    scope:tenant.settings
    settings    mail    true
The stored tenant keeps email disabled
    [Tags]    scope:tenant.settings
    settings    mail    false
The stored tenant keeps help links with translated titles
    [Tags]    scope:tenant.settings
    settings    help_links    [{"url": "https://example.invalid/robot/help", "title": "Robot help", "i18n": {"fr": {"title": "Aide robot"}}}]
The stored tenant keeps an empty help link list
    [Tags]    scope:tenant.settings
    settings    help_links    []
The stored tenant keeps its interface text overrides
    [Tags]    scope:tenant.settings
    settings    i18n    {"en": {"robot.contract.text": "Robot interface text"}, "fr": {"robot.contract.text": "Texte robot"}}
The stored tenant keeps English and French as its languages
    [Tags]    scope:tenant.settings
    settings    language_conf    {"enabled_language_codes": ["en", "fr"], "default_language_code": "en", "language_detection_policy": "browser-detect"}
The stored tenant keeps a scheduled date
    [Tags]    scope:tenant.settings
    settings    schedules    [{"id": "robot-schedule-1", "date": "2026-12-31T10:00:00.000Z", "name": "Robot schedule"}]
The stored tenant keeps its scheduled date identifiers
    [Tags]    scope:tenant.settings
    settings    schedulesIds    ["robot-schedule-1"]
The stored tenant keeps an empty scheduled date identifier list
    [Tags]    scope:tenant.settings
    settings    schedulesIds    []
The stored tenant keeps a synthetic Google API key object
    [Documentation]    Release 10.1's tenant integration settings take a Google API key
    ...                (admin-portal SettingsIntegrations.tsx:113).
    [Tags]    scope:tenant.settings    product:release-10.1
    settings    gapi_key    {"type": "service_account", "client_email": "robot@example.invalid"}
The stored tenant keeps the Google API account email
    [Tags]    scope:tenant.settings
    settings    gapi_email    "robot@example.invalid"
The stored tenant keeps the logo address
    [Tags]    scope:tenant.theme
    annotations    logo_url    "https://example.invalid/robot/tenant-logo.png"
The stored tenant keeps the style sheet
    [Tags]    scope:tenant.theme
    annotations    css    ".robot-tenant { color: #654321; }"
The stored tenant keeps an empty style sheet
    [Tags]    scope:tenant.theme
    annotations    css    ""
The stored tenant keeps its log time zone
    [Tags]    scope:tenant.settings    product:ovcs
    settings    logs_timezone    "Asia/Manila"

The tenant log export shows times in the tenant's log time zone
    [Documentation]    windmill services/audit_log_export.rs write_export: a tenant export without a
    ...                requested zone uses tenant_log_zone, the tenant's logs_timezone setting (:321-327),
    ...                and names it in the manifest the SQL export ends with (sql_footer).
    [Tags]    scope:tenant.settings    service-behaviour    -admin-authoring    -layer:admin-authoring    layer:service-behaviour    product:ovcs
    [Template]    NONE
    Given the current tenant settings are kept to be restored
    And the tenant administrator saves the tenant settings setting "logs_timezone" as "Asia/Manila"
    When the tenant administrator exports the tenant log as SQL
    Then the exported tenant log should show its times in "Asia/Manila"

Without a log time zone the tenant log export shows times in UTC
    [Tags]    scope:tenant.settings    service-behaviour    -admin-authoring    -layer:admin-authoring    layer:service-behaviour    product:ovcs
    [Template]    NONE
    Given the current tenant settings are kept to be restored
    And the tenant administrator removes the tenant settings setting "logs_timezone"
    When the tenant administrator exports the tenant log as SQL
    Then the exported tenant log should show its times in "UTC"

A log time zone that is not a zone leaves the tenant log export in UTC
    [Documentation]    tenant_log_zone falls back to UTC when the setting does not parse as a zone.
    [Tags]    scope:tenant.settings    service-behaviour    -admin-authoring    -layer:admin-authoring    layer:service-behaviour    product:ovcs
    [Template]    NONE
    Given the current tenant settings are kept to be restored
    And the tenant administrator saves the tenant settings setting "logs_timezone" as "Robot/Nowhere"
    When the tenant administrator exports the tenant log as SQL
    Then the exported tenant log should show its times in "UTC"
