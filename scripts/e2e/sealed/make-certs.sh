#!/bin/sh
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Makes, once per stack, what the sealed trustee keys e2e's hsm-service and
# runners share in /certs: a throwaway CA (its key is deleted), the
# hsm-service's and the Keycloak proxy's server certificates, a client
# certificate per trustee runner, the hsm-service's policy and its SoftHSM
# PIN.
#
#   TENANT_ID  the tenant the runners' trustees belong to
#   ISSUER     the realm issuer of the members' step-up tokens
#   TRUSTEES   the runners' trustee names, separated by spaces
set -eu
cd /certs
[ -f policy.json ] && exit 0
umask 077

key() {
    openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1.key"
}

# cert NAME EXTENDED_KEY_USAGE [DNS_NAME]
cert() {
    key "$1"
    {
        echo 'basicConstraints=critical,CA:FALSE'
        echo 'keyUsage=critical,digitalSignature'
        echo "extendedKeyUsage=$2"
        if [ -n "${3:-}" ]; then echo "subjectAltName=DNS:$3"; fi
    } > "$1.ext"
    openssl req -new -key "$1.key" -subj "/CN=$1" -out "$1.csr"
    openssl x509 -req -in "$1.csr" -CA ca.pem -CAkey ca.key -CAcreateserial \
        -days 2 -extfile "$1.ext" -out "$1.pem" 2>/dev/null
    rm "$1.csr" "$1.ext"
}

spki_sha256() {
    openssl x509 -in "$1.pem" -noout -pubkey \
        | openssl pkey -pubin -outform DER | sha256sum | cut -d ' ' -f 1
}

key ca
openssl req -x509 -new -key ca.key -subj '/CN=step e2e sealed trustee keys CA' \
    -days 2 -out ca.pem \
    -addext 'basicConstraints=critical,CA:TRUE' \
    -addext 'keyUsage=critical,keyCertSign,cRLSign'
cert hsm-service serverAuth hsm-service
cert keycloak-tls serverAuth keycloak-tls

callers=''
users=''
for trustee in $TRUSTEES; do
    cert "$trustee" clientAuth
    callers="$callers${callers:+,}
    {\"name\": \"trustee-$trustee\", \"spki_sha256\": \"$(spki_sha256 "$trustee")\",
     \"role\": {\"type\": \"trustee-server\", \"tenant_id\": \"$TENANT_ID\", \"trustee\": \"$trustee\"}}"
    users="$users${users:+, }\"trustee-$trustee\""
done
rm ca.key ca.srl

cat > policy.json <<POLICY
{
  "callers": [$callers
  ],
  "keys": [
    {
      "key_id": "trustee-keys/*",
      "algorithm": "aes256-data",
      "operations": ["seal", "open"],
      "purposes": ["trustee-keys-seal", "trustee-keys-check", "trustee-keys-tally"],
      "users": [$users],
      "gate": {"type": "trustee-keys"}
    }
  ],
  "trustee_members": {
    "issuer": "$ISSUER",
    "jwks_url": "$ISSUER/protocol/openid-connect/certs",
    "audience": "sequent-trustee-keys",
    "authorized_parties": ["admin-portal"],
    "algorithms": ["RS256"],
    "max_auth_age_seconds": 300,
    "acr_values": ["gold-mfa"],
    "tenant_id": "$TENANT_ID"
  }
}
POLICY
openssl rand -hex 16 > hsm-pin
chmod 0444 ./*.pem policy.json
chmod 0400 ./*.key hsm-pin
