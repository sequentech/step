---
id: admin_portal_tutorials_idp_attribute_transform_lookup
title: Transforming and Looking Up IdP Attributes
---

<!--
-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

## Overview

When voters log in through an external Identity Provider (IdP), the IdP often sends values that
Step can't store as they are:

- The value needs a **transform**. For example, the voter ID arrives as `<id>@<domain>` and the
  username must be `<id>`.
- The value has to be **translated** into a Step value. For example, the IdP sends a region and a
  precinct, and Step needs the voter's area.

Two pieces handle this, each with one job:

- The **Attribute Transform and Lookup** identity provider mapper computes the value. It works
  with SAML and OIDC identity providers and runs these steps on every login:

  1. **Source:** reads one or more SAML attributes or OIDC claims.
  2. **Extract:** keeps part of each value, using a regular expression (optional).
  3. **Normalize:** trims each value and sets its case.
  4. **Join:** joins the values with a separator when there are several sources.
  5. **Lookup:** translates the value through a table (optional).
  6. **Target:** stores the result in a user attribute, or in the username of a new user.

  If a step produces no value, the mapper leaves the target unset or stores a default value.

- The **Condition - Brokered Value** condition checks the result in the identity provider's login
  flows. Together with Keycloak's **Deny access** step, it rejects logins whose values are missing
  or invalid, before the user is created (see [Rejecting logins](#rejecting-logins)).

---

## Prerequisites

- Access to the Keycloak Admin Console.
- The `sequent.idp-attribute-mapper.jar` and `sequent.conditional-authenticators.jar` extensions
  in Keycloak's `providers/` directory (included in the Sequent Keycloak Docker image).
- A SAML or OpenID Connect identity provider configured in the election event realm.

---

## Step 1 – Add the Mapper

1. In the Keycloak Admin Console, select the election event realm.
2. Navigate to **Identity providers** and select the identity provider.
3. Open the **Mappers** tab and click **Add mapper**.
4. Set **Mapper type** to **Attribute Transform and Lookup**.
5. Fill in the configuration (see below) and click **Save**.

Add one mapper for each value you need, for example one for the username and one for the area.

---

## Configuration

| Parameter | Description | Default |
|---|---|---|
| **Sync mode override** | `import` sets the value only when the user is created. `force` updates it on every login. `legacy` behaves like `force`. | Identity provider's sync mode |
| **Sources** | SAML attribute names (or friendly names) or OIDC claims, in order. Use `$nameid` for the SAML NameID and `$id` for the brokered user ID (the SAML principal or the OIDC `sub`). The first value of each source is used. | — |
| **Extract regex** | Applied to each source value. The first capture group is kept, or the whole match if the expression has no group. A value that doesn't match is a miss. | none |
| **Separator** | Joins the values when there are several sources. | `:` |
| **Case** | `NONE`, `LOWER` or `UPPER`, applied to each value after trimming it. Lookup table keys get the same case. | `NONE` |
| **Lookup table** | Translates the joined value (see [Lookup table format](#lookup-table-format)). A value with no row is a miss. Without a table, the joined value is stored. | none |
| **Lookup table name** | Uses a table stored in the realm instead of **Lookup table** (see [Where the table is stored](#where-the-table-is-stored)). Set only one of the two. | none |
| **Target** | `USER_ATTRIBUTE` stores the value in **Target attribute**. `USERNAME` sets the username of users created on first login; existing usernames never change. | `USER_ATTRIBUTE` |
| **Target attribute** | User attribute to store the value in. `email`, `firstName` and `lastName` set those user properties. | — |
| **On miss** | What to do when a source is missing, extraction fails, or the table has no row (see [Behavior summary](#behavior-summary)). | `UNSET` |
| **Default value** | Value stored on a miss when **On miss** is `DEFAULT`. | — |

:::note
Step reads the voter's area from the user attribute `area-id`. Use that name as the
**Target attribute** of an area mapper.
:::

---

## Lookup Table Format

Each line is one of:

- `<value> = <key>, <key>, <from>..<to>`: every listed key, and every key in each range, maps to
  `<value>`.
- `<key>,<value>`: one key per line, for tables generated from another system.

Empty lines and lines that start with `#` are ignored. Both formats can be mixed.

A **range** covers the keys that share the prefix of `<from>` and whose last run of digits lies
between the digits of `<from>` and `<to>`. `<to>` can repeat the prefix or give only the digits.
When both bounds have the same number of digits, a key must have that many digits too:
`09:0001..09:0420` matches `09:0007` but not `09:7`. An exact key wins over a range.

```text
# area id = region:precinct keys
4b1f0c1e-3a3e-4f6e-9d1a-0c6c8f1d2a11 = 09:0001..0420, 09:0500
7c2e9b44-8d0f-4b9a-a1e3-5f2d6b7c8e22 = 09:0421..0499, 09:0501..0900
```

The table is checked when it is first used. Duplicate keys with different values, overlapping
ranges, reversed ranges and lines in neither format make the configuration invalid. A login
through an identity provider with an invalid mapper fails with a generic error, and the Keycloak
log says which line is wrong.

The table is parsed once and kept in memory until it changes. A login looks the value up in memory
and makes no network calls.

---

## Where the Table Is Stored

| Storage | Mapper setting | Use it for |
|---|---|---|
| In the mapper | **Lookup table** holds the table. | Small tables. Keycloak reads the mapper configuration, table included, from its database several times on every login. |
| In the realm | **Lookup table name** holds a name, and the realm attribute `idp-lookup-table.<name>` holds the table. | Large tables. Keycloak keeps realm attributes in memory, so the size of the table doesn't slow logins down. |

Several mappers can use the same named table. Each one applies its own **Case** to the keys.

A mapper with both settings, or with a name whose realm attribute is missing or empty, has an
invalid configuration, so logins through its identity provider fail with a generic error.

The Admin Portal stores area tables in the realm (see
[Managing the area table](#managing-the-area-table-in-the-admin-portal)). The tables don't appear
among the realm attributes in the Admin Portal, and can't be edited there as text. They are part of
the realm, so exporting and importing an election event includes them, and the import updates the
area IDs in them. An import removes tables that no mapper uses.

:::warning Upgrades and rollbacks
Keycloak versions without **Lookup table name** ignore the setting. They behave as if the mapper had
no table and store the joined key, such as `09:0150`, as the voter's area.

- Move a table to the realm only when every Keycloak node runs a version with the setting. Importing
  a table in the Admin Portal moves it. The Admin Portal refuses to import when the Keycloak node
  that answers has an older version, but it can't check the other nodes.
- Before going back to an older version, put the table back in **Lookup table** and clear
  **Lookup table name** (see [Moving a table back to the mapper](#moving-a-table-back-to-the-mapper)).
:::

---

## Managing the Area Table in the Admin Portal

The Admin Portal manages the tables of mappers whose **Target attribute** is `area-id`. The mapper
itself is created in Keycloak.

1. Open the election event and select the **Areas** tab.
2. Click **IdP Area Mapping**. The panel shows, for each area mapper, the format of its keys and how
   many keys, mapped areas and areas without a key it has. It names up to 50 areas without a key;
   **Export areas without a key** downloads all of them. It also warns about a table that Keycloak
   would refuse and about areas that aren't in the election event.
3. To change the table, click **Export CSV**, edit the file, and load it with **Import CSV**.

The CSV file has these columns:

| Column | Description |
|---|---|
| `key` | A key, or a range such as `09:0001..0420`, as described in [Lookup table format](#lookup-table-format). |
| `area_id` | ID of the area. |
| `area_name` | Name of the area, to make the exported file readable. Imports ignore it. |

```csv
key,area_id,area_name
09:0001..0420,4b1f0c1e-3a3e-4f6e-9d1a-0c6c8f1d2a11,North
09:0421..0499,7d9a2e35-61c4-4b0f-8f57-3b2c9e1a6d42,South
```

The file replaces the whole table. It is checked first, and the panel lists the wrong lines. Nothing
changes until the file has no errors and you confirm. Before you confirm, the panel shows how many
keys and ranges the file adds, removes and moves to another area. Check these numbers: a spreadsheet
can turn the key `0150` into `150` without a warning.

The file with the areas without a key has the same columns, with an empty `key`. To map those areas,
fill in their keys and add the rows to the exported table. Rows with an empty key can't be imported.

If other mappers use the same named table, the mapper gets a table of its own and the others keep
theirs. The table can't be changed while the election event is locked down.

New voters get their area from the new table. Voters who already logged in get it on their next
login, which can change their area, so avoid changing the table while voting is in progress. If the
mapper's sync mode is `import`, they keep the area they have.

A table with a `<key>,<value>` row whose key contains `..` can't be exported. Keycloak takes that key
literally, but it would be a range in the CSV file. Write the row as `<value> = <key>` if it should
be a range, or remove it.

| Action | Permissions |
|---|---|
| Open the panel | `area-read` and `keycloak-realm-attributes-read` |
| Export | The same, and `document-download` |
| Import | The same as to open the panel, `keycloak-realm-attributes-write` and `document-upload` |

---

## Behavior Summary

| On miss | New user | Returning user (`force` sync mode) |
|---|---|---|
| `UNSET` | The target stays empty, even if the identity provider supplied a value for it. | The attribute or user property is removed. |
| `DEFAULT` | The default value is stored. | The default value is stored. |

`DEFAULT` can't be used with target `USERNAME`, because every user without a value would get the same
username and share one account. That configuration is invalid, so logins through the identity
provider fail with a generic error.

The mapper never stops a login. To reject a login on a miss, leave **On miss** as `UNSET` and add a
check to the login flows (see [Rejecting logins](#rejecting-logins)).

---

## Rejecting Logins

The mappers run before the identity provider's login flows, and they store their results in the
login's brokered identity. The **Condition - Brokered Value** condition reads those results, so a
flow can check them and stop the login with Keycloak's **Deny access** step.

| Parameter | Description | Default |
|---|---|---|
| **Target** | `USERNAME` checks the username. `USER_ATTRIBUTE` checks **Attribute**. | `USER_ATTRIBUTE` |
| **Attribute** | User attribute to check. `email`, `firstName` and `lastName` check those user properties. | — |
| **Regex** | The value must match it entirely. Without a regex, any non-empty value matches. | none |
| **Negate output** | Inverts the result. Set it to deny access when the value does **not** match. | off |

Add each check to two flows:

- **First broker login flow:** runs only on a voter's first login, before the user is created. A
  rejected voter gets no account.
- **Post login flow:** runs on every login through the identity provider, after the mappers have
  updated the user. It catches returning voters whose values stopped being valid, for example a
  precinct that left the election.

### Set up a check

1. In **Authentication**, duplicate the **first broker login** flow, for example as
   `voter first broker login`.
2. Click **Add sub-flow**, name it after the check (for example `invalid voter ID`), and move it to
   the top of the flow. Set its requirement to **Conditional**.
3. In the sub-flow, add the condition **Condition - Brokered Value** with requirement
   **Required**, and configure it (see the examples below).
4. In the sub-flow, add the step **Deny access** with requirement **Required**. In its settings, set
   **Error message** to the message key or text the voter should see.
5. Repeat steps 2–4 for each check.
6. Create a flow for the post login checks, for example `voter post login`, with the same sub-flows
   for the checks that apply to returning voters. End it with the step **Allow access** with
   requirement **Required**: a flow whose only steps are skipped conditions fails every login.
7. In **Identity providers**, select the identity provider and set **First login flow override**
   and **Post login flow** to the two flows.

Test every check with a login before voting opens.

---

## Example – SAML: Voter ID from the NameID

The IdP sends a NameID such as `3f2b8c1a-9d4e-8a7b-b1c2-0d9e8f7a6b5c@idp.example.org`. The
username must be the part before `@`, and it must be a UUID version 8.

Mapper:

| Parameter | Value |
|---|---|
| Sync mode override | `import` |
| Sources | `$nameid` |
| Extract regex | `^([^@]+)@` |
| Case | `LOWER` |
| Target | `USERNAME` |
| On miss | `UNSET` |

Check in the first broker login flow:

| Step | Setting | Value |
|---|---|---|
| Condition - Brokered Value | Target | `USERNAME` |
| | Regex | `^[0-9a-f]{8}-[0-9a-f]{4}-8[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$` |
| | Negate output | on |
| Deny access | Error message | `Your voter ID is not valid. Contact your identity provider.` |

If the NameID has no `@`, the mapper leaves the username as the identity provider sent it, and the
check rejects the login because a username the mapper couldn't resolve counts as empty. The
username of an existing user never changes, so this check only belongs in the first broker login
flow.

## Example – SAML: Area from Region and Precinct

The IdP sends the attributes `region` (`09`) and `precinct` (`0150`).

Mapper:

| Parameter | Value |
|---|---|
| Sync mode override | `force` |
| Sources | `region`, `precinct` |
| Separator | `:` |
| Lookup table | The table from [Lookup table format](#lookup-table-format) |
| Target | `USER_ATTRIBUTE` |
| Target attribute | `area-id` |
| On miss | `UNSET` |

Check in both the first broker login flow and the post login flow:

| Step | Setting | Value |
|---|---|---|
| Condition - Brokered Value | Target | `USER_ATTRIBUTE` |
| | Attribute | `area-id` |
| | Negate output | on |
| Deny access | Error message | `Your precinct is not part of this election.` |

With `force`, a voter whose precinct changes at the IdP gets the new area on the next login. If the
new precinct isn't in the table, the mapper removes `area-id` and the post login check rejects the
login.

## Example – OIDC

The same mappers and checks work with an OpenID Connect identity provider. Use claim names as **Sources**,
for example `region` and `precinct`, or a dotted path such as `address.region`. The mapper looks
for each claim in the access token, then the ID token, then the user info response. Request the
scopes that release those claims in the identity provider's **Scopes** setting.

---

## Loading a Large Table through the Admin REST API

Load area tables in the [Admin Portal](#managing-the-area-table-in-the-admin-portal). For other
targets, a table with tens of thousands of lines is impractical to paste into the Admin Console.
Load it with the Admin REST API, and store it in the realm (see
[Where the table is stored](#where-the-table-is-stored)).

1. Get an admin access token:

   ```bash
   TOKEN=$(curl -s -d grant_type=password -d client_id=admin-cli \
     -d username="$ADMIN_USER" -d password="$ADMIN_PASSWORD" \
     "$KEYCLOAK_URL/realms/master/protocol/openid-connect/token" | jq -r .access_token)
   ```

2. Find the mapper:

   ```bash
   curl -s -H "Authorization: Bearer $TOKEN" \
     "$KEYCLOAK_URL/admin/realms/$REALM/identity-provider/instances/$IDP_ALIAS/mappers" \
     | jq '.[] | select(.identityProviderMapper == "sequent-attribute-lookup-idp-mapper") | {id, name}'
   ```

3. Store the contents of `table.txt` in the realm, with the name `precincts`:

   ```bash
   curl -s -H "Authorization: Bearer $TOKEN" "$KEYCLOAK_URL/admin/realms/$REALM" \
     | jq --rawfile table table.txt '.attributes["idp-lookup-table.precincts"] = $table' \
     > realm.json
   curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
     --data @realm.json "$KEYCLOAK_URL/admin/realms/$REALM"
   ```

   Send the whole realm, as above. Keycloak removes the attributes that the request doesn't list, and
   resets some other realm settings that are missing.

4. Make the mapper use it:

   ```bash
   MAPPER_ID=<id from step 2>
   MAPPER_URL="$KEYCLOAK_URL/admin/realms/$REALM/identity-provider/instances/$IDP_ALIAS/mappers/$MAPPER_ID"
   curl -s -H "Authorization: Bearer $TOKEN" "$MAPPER_URL" \
     | jq 'del(.config["lookup.table"]) | .config["lookup.table.name"] = "precincts"' > mapper.json
   curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
     --data @mapper.json "$MAPPER_URL"
   ```

   Later changes to the table only need step 3.

5. Check the Keycloak log on the next login. It reports the number of table entries and the parse
   time, or the line that makes the table invalid.

Test the new table with a login before voting opens: an invalid table fails every login through
the identity provider, and a table that misses precincts makes the area check reject those voters.

### Moving a Table Back to the Mapper

Do this before going back to a Keycloak version without **Lookup table name**. The Admin Portal can't
do it. `TOKEN` and `MAPPER_URL` are the ones from the steps above.

1. Save the mapper and its table. `TABLE_NAME` is the mapper's **Lookup table name**:

   ```bash
   curl -sS --fail -H "Authorization: Bearer $TOKEN" "$MAPPER_URL" > mapper.json
   TABLE_NAME=$(jq -r '.config["lookup.table.name"] // "" | gsub("^\\s+|\\s+$"; "")' mapper.json)
   curl -sS --fail -H "Authorization: Bearer $TOKEN" "$KEYCLOAK_URL/admin/realms/$REALM" \
     | jq -e -j --arg name "idp-lookup-table.$TABLE_NAME" \
       '.attributes[$name] // error("the mapper names no table in the realm")' > table.txt
   ```

   If a command prints an error or `table.txt` is empty, stop: the table was not saved.

2. Put the table in the mapper and clear the name, in one request:

   ```bash
   jq --rawfile table table.txt \
     'del(.config["lookup.table.name"]) | .config["lookup.table"] = $table' mapper.json \
     > mapper-with-table.json
   curl -sS --fail -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
     --data @mapper-with-table.json "$MAPPER_URL"
   ```

3. Check that the mapper has the table and no name. This must print `true`:

   ```bash
   curl -sS --fail -H "Authorization: Bearer $TOKEN" "$MAPPER_URL" \
     | jq --rawfile table table.txt '.config["lookup.table"] == $table and .config["lookup.table.name"] == null'
   ```

Repeat the steps for every mapper with a **Lookup table name**, and go back to the older version only
when all of them print `true`. The realm attribute can stay: older
versions ignore it.
