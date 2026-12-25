#!/bin/bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# stack.sh COMMAND: Ironkeep with our modules, and the Keycloak with those in Java, next to each other for e2e.py.
#
#   up [ironkeep|keycloak]     starts what does not run yet, with the realm files of the development container
#   fresh ironkeep|keycloak    the same with an empty database
#   fresh others               starts the stand-ins again
#   build                      compiles the program first
#   log ironkeep|keycloak      its log
#   down                       stops and removes everything
#
# On 127.0.0.1: Ironkeep 18200, Keycloak 18201, the stand-ins for all other services 18210, their mail server 18211.
#
# Ironkeep, its PostgreSQL and the stand-ins run in the container $BOX, where the program is also built; RUN runs a command
# in there, from this folder. Keycloak has a container of its own in the network $NET, which $BOX is in too.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

# This machine's own values, if it has any
[ ! -e local.env ] || . ./local.env
BOX=${E2E_BOX:?the name of the container with cargo, python3 and a PostgreSQL that trusts localhost}
NET=${E2E_NET:?the name of a network of Docker that it is in}
RUN=${E2E_RUN:-docker exec -i -w $PWD $BOX}
IMAGE=${E2E_KEYCLOAK_IMAGE:-step-backend-e2e-keycloak:local}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-/target/m-e2e}
REALMS=${E2E_REALMS:-$(git rev-parse --show-toplevel)/.devcontainer/keycloak/import}
STATE=${E2E_STATE:-${XDG_RUNTIME_DIR:-/tmp}/ironkeep-e2e-$(id -u)}
REF=ironkeep-ref-sequent
mkdir -p "$STATE"

# Settings that both servers get. The secrets are those of the development realms and of nobody else.
settings() { # URL_OF_THE_SERVER HOST_OF_THE_OTHERS PORT_OF_THE_DATABASE QUEUE
  cat <<END
HARVEST_DOMAIN=$2:18210
HASURA_ENDPOINT=http://$2:18210/v1/graphql
VIZ_OCR_URL=http://$2:18210
KEYCLOAK_URL=$1
KEYCLOAK_PUBLIC_URL=$1
KEYCLOAK_CLIENT_ID=service-account
KEYCLOAK_CLIENT_SECRET=zh0GWEjbynXJDcpF1YipFXUleEKTQiO0
SUPER_ADMIN_TENANT_ID=90505c8a-23a9-4cdf-a26b-4e19f6a097d5
MASTER_SECRET=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
ENV_SLUG=e2e
QUEUE_DB__HOST=$2
QUEUE_DB__PORT=$3
QUEUE_DB__DBNAME=$4
QUEUE_DB__USER=ironkeep
QUEUE_DB__PASSWORD=ironkeep
ELECTORAL_LOG_PUBLISH_FAILURE_POLICY=fail-request
KC_OTP_RESEND_INTERVAL=60
TWILIO_ACCOUNT_SID=
TWILIO_AUTH_TOKEN=
TWILIO_SERVICE_SID=
AWS_REGION=us-east-1
AWS_ACCESS_KEY_ID=e2e
AWS_SECRET_ACCESS_KEY=e2e
AWS_ENDPOINT_URL=http://$2:18210
KC_BOOTSTRAP_ADMIN_USERNAME=admin
KC_BOOTSTRAP_ADMIN_PASSWORD=admin
KC_PROXY_HEADERS=xforwarded
KC_SPI_X509CERT_LOOKUP_PROVIDER=nginx
KC_SPI_X509CERT_LOOKUP_NGINX_SSL_CLIENT_CERT=ssl-client-cert
END
}

# The options of the development container, but for mails and texts, which go to the stand-ins instead of the log.
OPTIONS=(--import-realm=${E2E_IMPORT:-true} --features=preview
  --spi-events-store--provider-default=sequent-privacy
  --spi-user-sessions--provider-default=sequent-privacy
  --spi-user-profile-declarative-user-profile-read-only-attributes=area-id,tenant-id
  '--spi-user-profile-declarative-user-profile-admin-read-only-attributes=sequent.admin-read-only.*'
  --spi-truststore-provider=url
  --spi-x509cert-lookup-provider=nginx
  --spi-x509cert-lookup-nginx-ssl-client-cert=ssl-client-cert
  --spi-x509cert-lookup-nginx-trust-proxy-verification=false
  --spi-email-sender-provider=default --spi-email-sender-default-enabled=true --spi-email-sender-dummy-enabled=false
  --spi-sms-sender-provider=aws --spi-sms-sender-aws-enabled=true --spi-sms-sender-dummy-enabled=false)

say() { echo "$*" >&2; }
sql() { $RUN psql -qtA -h localhost -U ironkeep "$@"; }
answers() { curl -s -o /dev/null -m 2 "$1"; }
wait_for() { # URL SECONDS NAME COMMAND_THAT_SAYS_WHETHER_IT_STILL_RUNS..
  local url=$1 seconds=$2 name=$3; shift 3
  for _ in $(seq "$seconds"); do answers "$url" && return; "$@" || break; sleep 1; done
  say "$name does not answer; see: $0 log"; return 1
}
runs() { [ "$(docker inspect "$REF" --format '{{.State.Running}}')" = true ]; }
address() { docker inspect "$BOX" --format "{{(index .NetworkSettings.Networks \"$NET\").IPAddress}}"; }
own_database() { # NAME [SCRIPT]
  [ -n "$(sql -d postgres -c "select 1 from pg_database where datname = '$1'")" ] && return
  sql -d postgres -c "create database $1"
  [ -z "${2:-}" ] || sql -d "$1" -f "$PWD/$2"
}

others() {
  answers http://127.0.0.1:18210/_log && return
  $RUN bash -c "setsid python3 '$PWD/standins.py' serve 18210 18211 18212 > /tmp/e2e-standins.log 2>&1 < /dev/null & echo \$! > /tmp/e2e-standins.pid"
  setsid python3 standins.py forward "$(address)" 18200 18210 18211 > "$STATE/forward.log" 2>&1 < /dev/null &
  echo $! > "$STATE/forward.pid"
  wait_for http://127.0.0.1:18210/_log 15 "The stand-ins" true
}

ironkeep() {
  answers http://127.0.0.1:18200/realms/master && { say "Ironkeep runs"; return; }
  own_database e2e_ironkeep; own_database e2e_queue_ironkeep queue.sql
  # What runs is a copy, so that the next build does not touch it
  { printf 'set -a\n'; settings http://127.0.0.1:18200 localhost 5432 e2e_queue_ironkeep
    printf 'KC_HTTP_HOST=0.0.0.0\nKC_HTTP_PORT=18200\nKC_DB_URL=postgres://ironkeep@localhost/e2e_ironkeep\nset +a\n'
    printf 'home=/tmp/e2e-ironkeep; mkdir -p $home/data/import $home/bin; export IK_HOME=$home\n'
    printf 'cp %q/*.json $home/data/import/\n' "$REALMS"
    printf 'cp --remove-destination %q/debug/sequent-ironkeep $home/bin/\n' "$CARGO_TARGET_DIR"
    printf 'cd $home; setsid $home/bin/sequent-ironkeep start-dev'; printf ' %q' "${OPTIONS[@]}"
    printf ' > /tmp/e2e-ironkeep.log 2>&1 < /dev/null &\necho $! > /tmp/e2e-ironkeep.pid\n'
  } > "$STATE/ironkeep.sh"
  cp "$STATE/ironkeep.sh" .run-ironkeep.sh; $RUN bash "$PWD/.run-ironkeep.sh"; rm -f .run-ironkeep.sh
  wait_for http://127.0.0.1:18200/realms/master 40 Ironkeep true
}

stop() { # NAME WHAT_ITS_COMMAND_CONTAINS: only the process that this script has started itself
  $RUN bash -c 'p=$(cat "/tmp/e2e-$1.pid" 2>/dev/null) || exit 0; grep -q "$2" "/proc/$p/cmdline" 2>/dev/null || exit 0
    kill $p; for _ in $(seq 50); do [ -e /proc/$p ] || break; sleep 0.1; done' - "$1" "$2"
}
stop_ironkeep() { stop ironkeep sequent-ironkeep; }
stop_others() {
  stop standins standins.py
  local p; p=$(cat "$STATE/forward.pid" 2>/dev/null) || return 0
  ! grep -q standins.py "/proc/$p/cmdline" 2>/dev/null || kill "$p"
}

keycloak() {
  answers http://127.0.0.1:18201/realms/master && { say "Keycloak runs"; return; }
  # Not its H2: the listener for the electoral log needs the driver of PostgreSQL, which Keycloak only has with its database
  own_database e2e_keycloak; own_database e2e_queue_keycloak queue.sql
  docker rm -f "$REF" > /dev/null 2>&1 || true
  settings http://127.0.0.1:18201 "$BOX" 18212 e2e_queue_keycloak > "$STATE/keycloak.env"
  printf 'KC_HTTP_PORT=18201\nKC_DB=postgres\nKC_DB_URL_HOST=%s\nKC_DB_URL_PORT=18212\nKC_DB_URL_DATABASE=e2e_keycloak\nKC_DB_USERNAME=ironkeep\nKC_DB_PASSWORD=x\n' "$BOX" >> "$STATE/keycloak.env"
  docker run -d --name "$REF" --network "$NET" --cpus 2 --memory 2g -p 127.0.0.1:18201:18201 \
    --env-file "$STATE/keycloak.env" -v "$REALMS:/opt/keycloak/data/import:ro" \
    "$IMAGE" start-dev "${OPTIONS[@]}" > /dev/null
  wait_for http://127.0.0.1:18201/realms/master 180 Keycloak runs
}

case ${1:-} in
  build) $RUN env CARGO_TARGET_DIR="$CARGO_TARGET_DIR" cargo build -q -p sequent-ironkeep --manifest-path "$PWD/../Cargo.toml" ;;
  up) others; case ${2:-both} in both) keycloak & ironkeep; wait ;; ironkeep | keycloak) $2 ;; esac ;;
  fresh)
    [ "${2:-}" != others ] || stop_others
    others
    case ${2:-} in
      ironkeep) stop_ironkeep; for d in e2e_ironkeep e2e_queue_ironkeep; do sql -d postgres -c "drop database if exists $d with (force)"; done ;;
      keycloak) docker rm -f "$REF" > /dev/null 2>&1 || true; for d in e2e_keycloak e2e_queue_keycloak; do sql -d postgres -c "drop database if exists $d with (force)"; done ;;
      others) ;;
      *) say "fresh what?"; exit 2 ;;
    esac
    $2 ;;
  log) case ${2:-} in ironkeep) $RUN cat /tmp/e2e-ironkeep.log ;; keycloak) docker logs "$REF" 2>&1 ;; *) exit 2 ;; esac ;;
  down)
    stop_ironkeep; stop_others; docker rm -f "$REF" > /dev/null 2>&1 || true
    for d in e2e_ironkeep e2e_queue_ironkeep e2e_keycloak e2e_queue_keycloak; do sql -d postgres -c "drop database if exists $d with (force)"; done ;;
  *) sed -n '7,23s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac
