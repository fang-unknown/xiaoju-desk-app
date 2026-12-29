#!/bin/bash
# Read the signing key only from stdin. Publish the signature only after verification.
set -euo pipefail
root=$(cd "$(dirname "$0")" && pwd)
dir=${1:?expected release folder}
tag=${2:?expected release tag}
python3 "$root/release_manifest.py" "$dir" "$tag" --verify unsigned
openssl rsa -pubin -in "$root/release-key.pem" -RSAPublicKey_out -outform DER | cmp - "$root/release-key.der"
openssl rsa -pubin -in "$root/release-key.pem" -modulus -noout | cut -d= -f2 | xxd -r -p | openssl base64 -A | cmp - "$root/release-modulus.b64"
signature=$(mktemp "$dir/.signature.XXXXXXXX")
trap 'rm -f "$signature"' EXIT
openssl dgst -sha256 -sign /dev/stdin -out "$signature" "$dir/SHA256SUMS"
openssl dgst -sha256 -verify "$root/release-key.pem" -signature "$signature" "$dir/SHA256SUMS"
mv "$signature" "$dir/SHA256SUMS.sig"
