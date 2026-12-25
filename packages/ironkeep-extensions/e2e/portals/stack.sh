#!/bin/bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# stack.sh COMMAND: the admin portal and the voting portal of the platform with Ironkeep in place of Keycloak.
#
#   up          starts what does not run yet, and prepares the realms as an administrator would
#   fresh       the same with empty databases
#   restart     only Ironkeep, with the program that was compiled last
#   build       compiles the program of Ironkeep first
#   test [ARG]  drives the portals in a browser: flows.mjs
#   log ironkeep|serve|postgres|hasura|harvest
#   down        stops everything and removes its data
#
# All on localhost: the admin portal 18220, the voting portal 18221, public files 18222, Ironkeep 18230, Hasura 18240.
#
# As in ../stack.sh, Ironkeep and the servers of Python run in the container $BOX, and PostgreSQL, Hasura and Harvest in
# containers of their own in the network $NET. The same addresses work in $BOX, where the browser of the tests is, and
# on this machine. Values of this machine are in local.env, here or one folder up.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
for f in ../local.env local.env; do [ ! -e $f ] || . ./$f; done
export BOX=${E2E_BOX:?the name of the container with cargo, python3 and node} NET=${E2E_NET:?the network of Docker that it is in}
RUN=${E2E_RUN:-docker exec -i -w $PWD $BOX}
# The built portals in admin/ and voting/, and in backend/ the files of step at the revision of $PROGRAMS
PORTALS=${E2E_PORTALS:?the folder with the built portals}
export BACKEND=$PORTALS/backend
# A folder with the programs harvest and windmill; without it, the stand-ins of ../standins.py answer for Harvest
export PROGRAMS=${E2E_PROGRAMS:-}
export HARVEST_DOMAIN=portals-harvest:8400
[ -n "$PROGRAMS" ] || HARVEST_DOMAIN=$BOX:18210
EVENT_LOG=electoral_log_33f18502a67c48538333a58630663559
STANDINS=${E2E_STANDINS:-$PWD/../standins.py}
# Set E2E_WITHOUT_CODES for a program that cannot send codes: people then log in with the password only
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-/target/m-portals}
REALMS=${E2E_REALMS:-$(git rev-parse --show-toplevel)/.devcontainer/keycloak/import}
STATE=${E2E_STATE:-${XDG_RUNTIME_DIR:-/tmp}/ironkeep-portals-$(id -u)}
mkdir -p "$STATE"

say() { echo "$*" >&2; }
compose() { docker compose ${PROGRAMS:+--profile harvest} --progress quiet "$@"; }
answers() { curl -s -o /dev/null -m 2 "$1"; }
wait_for() { # URL SECONDS NAME
  for _ in $(seq "$2"); do answers "$1" && return; sleep 1; done
  say "$3 does not answer; see: $0 log"; return 1
}
sql() { docker compose exec -T portals-postgres psql -v ON_ERROR_STOP=1 -qtAU postgres "$@"; }
address() { docker inspect "$BOX" --format "{{(index .NetworkSettings.Networks \"$NET\").IPAddress}}"; }
# In $BOX: NAME PORT COMMAND.. unless something listens there
background() {
  local name=$1 port=$2; shift 2
  $RUN bash -c '(exec 3<> /dev/tcp/127.0.0.1/'"$port"') 2> /dev/null || { setsid "$@" > /tmp/portals-'"$name"'.log 2>&1 < /dev/null & echo $! > /tmp/portals-'"$name"'.pid; }' - "$@"
}
stop() { # NAME WORD_OF_ITS_COMMAND
  $RUN bash -c 'p=$(cat /tmp/portals-$1.pid 2>/dev/null) || exit 0; grep -q "$2" /proc/$p/cmdline 2>/dev/null || exit 0
    kill $p; for _ in $(seq 50); do [ -e /proc/$p ] || break; sleep 0.1; done' - "$1" "$2"
}

settings() {
  cat <<END
KC_HTTP_HOST=0.0.0.0
KC_HTTP_PORT=18230
KC_DB_URL=postgres://ironkeep:ironkeep@portals-postgres/ironkeep
KC_BOOTSTRAP_ADMIN_USERNAME=admin
KC_BOOTSTRAP_ADMIN_PASSWORD=admin
KEYCLOAK_URL=http://localhost:18230
KEYCLOAK_PUBLIC_URL=http://localhost:18230
KEYCLOAK_CLIENT_ID=service-account
KEYCLOAK_CLIENT_SECRET=zh0GWEjbynXJDcpF1YipFXUleEKTQiO0
HASURA_ENDPOINT=http://portals-hasura:18240/v1/graphql
HARVEST_DOMAIN=$HARVEST_DOMAIN
SUPER_ADMIN_TENANT_ID=90505c8a-23a9-4cdf-a26b-4e19f6a097d5
MASTER_SECRET=0a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20212223242526272829
ENV_SLUG=dev
QUEUE_DB__HOST=portals-postgres
QUEUE_DB__PORT=5432
QUEUE_DB__DBNAME=dev_queues
QUEUE_DB__USER=queue_producer
QUEUE_DB__PASSWORD=queue_producer_dev
ELECTORAL_LOG_PUBLISH_FAILURE_POLICY=fail-request
KC_OTP_RESEND_INTERVAL=60
AWS_REGION=us-east-1
AWS_ACCESS_KEY_ID=e2e
AWS_SECRET_ACCESS_KEY=e2e
AWS_ENDPOINT_URL=http://localhost:18210
END
}
OPTIONS=(--import-realm --features=preview
  --spi-events-store--provider-default=sequent-privacy
  --spi-user-sessions--provider-default=sequent-privacy
  --spi-user-profile-declarative-user-profile-read-only-attributes=area-id,tenant-id
  '--spi-user-profile-declarative-user-profile-admin-read-only-attributes=sequent.admin-read-only.*'
  --spi-truststore-provider=url
  --spi-email-sender-provider=default --spi-email-sender-default-enabled=true --spi-email-sender-dummy-enabled=false
  --spi-sms-sender-provider=aws --spi-sms-sender-aws-enabled=true --spi-sms-sender-dummy-enabled=false)

others() { # The stand-ins for the services that this stack has no better answer for
  $RUN bash -c '(exec 3<> /dev/tcp/127.0.0.1/18210) 2> /dev/null' || background standins 18210 python3 "$STANDINS" serve 18210 18211 18212
}

ironkeep() {
  answers http://127.0.0.1:18230/realms/master && { say "Ironkeep runs"; return; }
  { printf 'set -a\n'; settings; printf 'set +a\nhome=/tmp/portals-ironkeep; mkdir -p $home/data/import $home/bin; export IK_HOME=$home\n'
    printf 'cp %q/*.json $home/data/import/\n' "$REALMS"
    # What runs is a copy, so that the next build does not touch it
    printf 'cp --remove-destination %q/debug/sequent-ironkeep $home/bin/\ncd $home; exec $home/bin/sequent-ironkeep start-dev' "$CARGO_TARGET_DIR"
    printf ' %q' "${OPTIONS[@]}"; echo
  } > .run-ironkeep.sh
  background ironkeep 18230 bash "$PWD/.run-ironkeep.sh"
  wait_for http://127.0.0.1:18230/realms/master 60 Ironkeep
  rm -f .run-ironkeep.sh
}

forward() {
  answers http://127.0.0.1:18222/calls && return
  [ ! -e "$STATE/forward.pid" ] || kill "$(cat "$STATE/forward.pid")" 2> /dev/null || true
  setsid python3 "$STANDINS" forward "$(address)" 18220 18221 18222 18230 18241 > "$STATE/forward.log" 2>&1 < /dev/null &
  echo $! > "$STATE/forward.pid"
}

# A published ballot: its rows, and its files as Windmill writes them
ballot() {
  local folder file; folder=$(mktemp -d)
  python3 -I ballot.py "$folder" > "$folder/rows.sql"
  sql < "$folder/rows.sql"
  # Votes are in a database of the event, which Windmill makes together with the event
  if [ -z "$(sql -c "select 1 from pg_database where datname = '$EVENT_LOG'")" ]; then
    sql -c "create database $EVENT_LOG owner electoral_log"
    sql -U electoral_log -d "$EVENT_LOG" < "$BACKEND/packages/electoral-log/schema.sql"
  fi
  while read -r file; do
    compose exec -T portals-minio curl -sf --aws-sigv4 aws:amz:us-east-1:s3 --user minio_user:minio_pass -H 'Content-Type: application/json' -H 'x-amz-content-sha256: UNSIGNED-PAYLOAD' \
      -X PUT --data-binary @- "http://127.0.0.1:18241/election-event-documents/$file" < "$folder/$file"
  done < <(cd "$folder" && find tenant-* -type f)
  rm -r "$folder"
}

up() {
  compose up -d portals-postgres --wait
  forward; others
  background hasura 18240 python3 "$STANDINS" forward portals-hasura 18240
  ironkeep
  background serve 18220 python3 "$PWD/serve.py" "$PORTALS" http://localhost:18230 http://localhost:18240/v1/graphql
  $RUN python3 "$PWD/prepare.py" http://localhost:18230 ${E2E_WITHOUT_CODES:+without-codes}
  sql -d ironkeep < keycloak-views.sql
  if [ -n "$PROGRAMS" ]; then # Harvest does not start without its buckets
    compose up -d portals-minio --wait
    for bucket in public election-event-documents; do
      compose exec -T portals-minio curl -s -o /dev/null --aws-sigv4 aws:amz:us-east-1:s3 --user minio_user:minio_pass -X PUT "http://127.0.0.1:18241/$bucket"
    done
    background files 18241 python3 "$STANDINS" forward portals-minio 18241
  fi
  compose up -d --wait
  sql < event.sql
  [ -z "$PROGRAMS" ] || ballot
  say "The admin portal: http://localhost:18220 (admin / admin). The voting portal: http://localhost:18221"
}

case ${1:-} in
  up) up ;;
  fresh) "$0" down; up ;;
  ballot) ballot ;;
  restart) stop ironkeep sequent-ironkeep; ironkeep ;;
  build) $RUN cargo build -q -p sequent-ironkeep --manifest-path "$PWD/../../Cargo.toml" ;;
  test) shift; $RUN env E2E_WITHOUT_CODES="${E2E_WITHOUT_CODES:-}" PORTALS="$PORTALS" PLAYWRIGHT_FROM="${E2E_PLAYWRIGHT:?a folder whose node_modules have playwright}" node "$PWD/flows.mjs" "$@" ;;
  log) case ${2:-} in ironkeep | serve | standins) $RUN cat "/tmp/portals-$2.log" ;; *) compose logs --no-log-prefix "portals-${2:?of what?}" ;; esac ;;
  down)
    stop ironkeep sequent-ironkeep; stop serve serve.py; stop hasura standins.py; stop files standins.py; stop standins standins.py
    [ ! -e "$STATE/forward.pid" ] || kill "$(cat "$STATE/forward.pid")" 2> /dev/null || true
    docker compose --profile harvest down -v --timeout 5 ;;
  *) sed -n '7,22s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac
