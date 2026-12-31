#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# After mvn package in sequent-theme, run this script with the Keycloak distribution
# ZIP for the version in packages/Dockerfile.keycloak. Requires Java 21 on PATH.
set -euo pipefail

module="$(cd "$(dirname "$0")/../../.." && pwd)"
work="$(mktemp -d)"
pid=
cleanup() {
  if [[ -n "$pid" ]]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT
unzip -q "${1:?pass the Keycloak distribution ZIP}" -d "$work"
dist=("$work"/keycloak-*)
keycloak="${dist[0]}"
cp "$module/target/sequent.sequent-theme.jar" "$keycloak/providers/"
imports="$keycloak/data/import"
mkdir -p "$imports"

# Master uses the default theme with i18n off. The voting theme inherits its layout.
cat > "$imports/voting-realm.json" <<'JSON'
{"realm":"voting","enabled":true,"loginTheme":"sequent.voting-portal",
 "internationalizationEnabled":false}
JSON
cat > "$imports/tenant-realm.json" <<'JSON'
{"realm":"tenant","enabled":true,"loginTheme":"sequent.admin-portal",
 "internationalizationEnabled":true,"supportedLocales":["en","es"],"defaultLocale":"en"}
JSON
cat > "$imports/election-realm.json" <<'JSON'
{"realm":"election","enabled":true,"loginTheme":"sequent.voting-portal",
 "internationalizationEnabled":true,"supportedLocales":["en","es"],"defaultLocale":"en",
 "attributes":{"language_detection_policy":"force-default","forced_language_code":"es"}}
JSON

: > "$work/server.log"
env -i PATH="$PATH" HOME="$work" APP_VERSION=test APP_HASH=test \
  JAVA_OPTS_APPEND="-XX:ActiveProcessorCount=2" \
  "$keycloak/bin/kc.sh" start-dev --http-host=127.0.0.1 --http-port=0 --db=dev-mem \
  --spi-theme--default=sequent.admin-portal --import-realm > "$work/server.log" 2>&1 &
pid=$!
for _ in {1..180}; do
  base=$(sed -nE 's|.*Listening on: (http://127\.0\.0\.1:[0-9]+).*|\1|p' "$work/server.log")
  [[ -n "$base" ]] && break
  kill -0 "$pid" 2>/dev/null || break
  sleep 1
done
[[ -n "$base" ]] || { tail -30 "$work/server.log" >&2; exit 1; }

for realm in master voting tenant election; do
  echo "Checking $realm login"
  page="$work/$realm.html"
  language=en
  if [[ "$realm" == tenant ]]; then language=es; fi
  curl -fsS --max-time 15 -G "$base/realms/$realm/protocol/openid-connect/auth" \
    --data-urlencode "redirect_uri=$base/admin/$realm/console/" \
    -d 'client_id=security-admin-console&scope=openid&response_type=code&state=test&nonce=test' \
    -d 'code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256' \
    -H "Accept-Language: $language" -o "$page"
  theme=sequent.voting-portal
  if [[ "$realm" == master || "$realm" == tenant ]]; then theme=sequent.admin-portal; fi
  grep -Fq "/login/$theme/" "$page"
  grep -Fq 'id="kc-form-login"' "$page"
  grep -Fq 'id="password"' "$page"
  grep -Fq "action=\"$base/realms/$realm/login-actions/authenticate?" "$page"
  if [[ "$realm" == tenant || "$realm" == election ]]; then
    grep -Fq " lang=\"$language\"" "$page"
    grep -Fq 'data-lang="en"' "$page"
    grep -Fq 'data-lang="es"' "$page"
    if [[ "$realm" == election ]]; then
      grep -Fq 'var internalLocale = "es"' "$page"
    elif grep -Fq 'enforceDefaultLocale' "$page"; then
      echo "Unexpected forced language in $realm" >&2
      exit 1
    fi
  elif grep -Eq 'id="kc-locale"|enforceDefaultLocale' "$page"; then
    echo "Unexpected language controls in $realm" >&2
    exit 1
  fi
done
if grep -Fq 'InvalidReferenceException' "$work/server.log"; then
  echo "Missing FreeMarker reference" >&2
  exit 1
fi
