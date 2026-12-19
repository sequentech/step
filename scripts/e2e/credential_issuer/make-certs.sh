#!/bin/sh
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Makes, once per stack, what the battery's test voter credential issuer and
# its callers share: a throwaway CA (its key is deleted at once), the issuer's
# server certificate, one client certificate per caller, and the issuer's
# Ed25519 key. Nothing here is a real secret; everything lives in the run's own
# Compose volumes and goes with them.
#
#   ISSUER_DIR   the issuer's files: CA, server certificate and key, Ed25519 key
#   CLIENTS_DIR  the callers' files: CA, NAME.pem and NAME.key per caller
#   PUBLIC_DIR   what anyone may read: CA, the issuer's public key (hex, base64)
#   CALLERS      the callers' names, separated by spaces (their certificates' CN)
#   ISSUER_HOST  the issuer's DNS name on the Compose network
set -eu
: "${ISSUER_DIR:?}" "${CLIENTS_DIR:?}" "${PUBLIC_DIR:?}" "${CALLERS:?}" "${ISSUER_HOST:?}"
[ -f "$PUBLIC_DIR/public-key.hex" ] && exit 0
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

key() {
    openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1.key" 2> /dev/null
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
        -days 2 -extfile "$1.ext" -out "$1.pem" 2> /dev/null
    rm "$1.csr" "$1.ext"
}

key ca
openssl req -x509 -new -key ca.key -subj '/CN=step e2e test voter credential issuer CA' \
    -days 2 -out ca.pem \
    -addext 'basicConstraints=critical,CA:TRUE' \
    -addext 'keyUsage=critical,keyCertSign,cRLSign'
cert issuer serverAuth "$ISSUER_HOST"
for caller in $CALLERS; do
    cert "$caller" clientAuth
done
rm ca.key ca.srl

openssl genpkey -algorithm ED25519 -out ed25519.key
openssl pkey -in ed25519.key -pubout -outform DER | tail -c 32 > public-key.raw
[ "$(wc -c < public-key.raw)" -eq 32 ] || { echo 'not an Ed25519 public key' >&2; exit 1; }

mkdir -p "$ISSUER_DIR" "$CLIENTS_DIR" "$PUBLIC_DIR"
cp ca.pem issuer.pem issuer.key ed25519.key "$ISSUER_DIR/"
cp ca.pem "$CLIENTS_DIR/"
for caller in $CALLERS; do
    cp "$caller.pem" "$caller.key" "$CLIENTS_DIR/"
done
umask 022
cp ca.pem "$PUBLIC_DIR/"
od -An -v -tx1 public-key.raw | tr -d ' \n' > "$PUBLIC_DIR/public-key.hex.tmp"
openssl base64 -A -in public-key.raw > "$PUBLIC_DIR/public-key.b64"
# Written last: its presence means the set is complete.
mv "$PUBLIC_DIR/public-key.hex.tmp" "$PUBLIC_DIR/public-key.hex"
echo "Test voter credential issuer key made: ed25519 $(cat "$PUBLIC_DIR/public-key.hex")"
