#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
umask 077

if ! command -v docker >/dev/null || ! docker compose version >/dev/null 2>&1; then
    echo "Docker with the Compose plugin is required." >&2
    exit 1
fi

proxy_mode=0
if [[ "${2:-}" == "--behind-proxy" ]]; then
    proxy_mode=1
elif [[ $# -gt 1 ]]; then
    echo "Usage: ./infra/deploy.sh reg.example.com [--behind-proxy]" >&2
    exit 1
fi

if [[ ! -f .env ]]; then
    domain="${1:-}"
    if [[ ! "$domain" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?$ ]] || [[ "$domain" != *.* ]] || [[ "$domain" == *..* ]]; then
        echo "Usage (first run): ./infra/deploy.sh reg.example.com" >&2
        exit 1
    fi
    if [[ -e .env ]]; then
        echo ".env exists but is not a regular file." >&2
        exit 1
    fi
    password="$(od -An -tx1 -N32 /dev/urandom | tr -d '[:space:]')"
    printf 'RMS_DOMAIN=%s\nPOSTGRES_PASSWORD=%s\nRMS_PROXY_MODE=%s\n' "$domain" "$password" "$proxy_mode" > .env.tmp
    mv .env.tmp .env
    echo "Created private .env. Keep it with your database backups."
elif [[ $# -gt 0 ]]; then
    echo ".env already exists. Edit RMS_DOMAIN there if the address must change." >&2
    exit 1
fi

chmod 600 .env

compose=(docker compose -f compose.yaml)
if grep -qx 'RMS_PROXY_MODE=1' .env; then
    compose+=(-f compose.proxy.yaml)
fi

"${compose[@]}" config --quiet
"${compose[@]}" up -d --build --wait

setup_status="$("${compose[@]}" exec -T backend curl --fail --silent http://127.0.0.1:8080/api/admin/initial-setup)"
if [[ "$setup_status" == *'"needs_setup":true'* ]]; then
    echo
    "${compose[@]}" exec -T --user rms backend icpc-check-in-backend initial-setup-code
    echo "Open https://$(sed -n 's/^RMS_DOMAIN=//p' .env) and create the first administrator with this one-hour code."
elif [[ "$setup_status" == *'"needs_setup":false'* ]]; then
    echo "RMS is running. Existing administrator can sign in."
else
    echo "Unexpected setup response: $setup_status" >&2
    exit 1
fi
