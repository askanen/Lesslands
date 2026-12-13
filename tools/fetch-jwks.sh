#!/usr/bin/env bash
set -euo pipefail

usage() {
    echo "usage: $0 [output.json]" >&2
    echo "Fetches Minecraft's sign-in key set for Lesslands (default output: ./jwks.json)." >&2
    exit 2
}

[ "$#" -le 1 ] || usage
case "${1:-}" in -h | --help) usage ;; esac

OUT="${1:-jwks.json}"
VERSION="${LESSLANDS_GAME_VERSION:-1.26.70}"
DISCOVERY="https://client.discovery.minecraft-services.net/api/v1.0/discovery/MinecraftPE/builds/$VERSION"
DISCOVERY_MAX=262144
DOCUMENT_MAX=65536

fail() {
    echo "fetch-jwks: $*" >&2
    exit 1
}

command -v curl >/dev/null || fail "curl is required"
[[ "$VERSION" =~ ^[0-9]+(\.[0-9]+)*$ ]] || fail "bad game version '$VERSION'"

fetch() {
    local url="$1" max="$2" body
    body="$(curl --proto '=https' --tlsv1.2 --max-redirs 0 --fail --silent --show-error \
        --connect-timeout 10 --max-time 15 --max-filesize "$max" \
        --user-agent "lesslands-fetch-jwks" "$url" | head -c "$((max + 1))")" ||
        fail "cannot fetch $url"
    [ "${#body}" -le "$max" ] || fail "$url answered more than $max bytes"
    printf '%s' "$body" | tr -d '\r\n'
}

field() {
    sed -n 's/.*"'"$1"'"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | sed 's#\\/#/#g'
}

trusted() {
    [[ "$1" =~ ^https://([A-Za-z0-9-]+\.)+minecraft-services\.net(/[A-Za-z0-9._~/-]*)?$ ]]
}

discovery="$(fetch "$DISCOVERY" "$DISCOVERY_MAX")"
auth="$(printf '%s' "$discovery" |
    sed -n 's/.*"auth"[[:space:]]*:[[:space:]]*{[[:space:]]*"prod"[[:space:]]*:[[:space:]]*{\([^}]*\)}.*/\1/p')"
issuer="$(printf '%s' "$auth" | field issuer)"
[ -n "$issuer" ] || fail "no auth issuer in the discovery answer"
issuer="${issuer%/}"
trusted "$issuer" || fail "unexpected issuer '$issuer'"

document="$(fetch "$issuer/.well-known/openid-configuration" "$DOCUMENT_MAX")"
jwks_uri="$(printf '%s' "$document" | field jwks_uri)"
trusted "$jwks_uri" || fail "unexpected jwks_uri '$jwks_uri'"
declared="$(printf '%s' "$document" | field issuer)"
[ "${declared%/}" = "$issuer" ] || fail "the OpenID document names issuer '$declared'"

keys="$(fetch "$jwks_uri" "$DOCUMENT_MAX")"
[[ "$keys" =~ \"keys\"[[:space:]]*:[[:space:]]*\[ ]] || fail "the key set has no keys array"
[[ "$keys" == *'"kty"'*'"RSA"'* ]] || fail "the key set has no RSA key"

dir="$(dirname -- "$OUT")"
[ -d "$dir" ] || fail "folder $dir does not exist"
tmp="$(mktemp "$dir/.jwks.XXXXXX")"
trap 'rm -f -- "$tmp"' EXIT
printf '%s\n' "$keys" >"$tmp"
chmod 644 "$tmp"
mv -f -- "$tmp" "$OUT"
trap - EXIT
echo "fetch-jwks: wrote $(printf '%s' "$keys" | grep -o '"kid"' | wc -l | tr -d ' ') keys to $OUT"
