#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
umask 077

if [[ ! -f .env || $# -ne 1 ]]; then
    echo "Usage: ./infra/backup.sh /path/to/private/backup-directory" >&2
    exit 1
fi
destination="$(realpath -m "$1")"
case "$destination" in
    "$PWD"|"$PWD"/*)
        echo "Backups must be stored outside the repository." >&2
        exit 1
        ;;
esac
mkdir -p -m 0700 "$destination"
backup="$destination/rms-$(date -u +%Y%m%dT%H%M%SZ)"
mkdir -m 0700 "$backup"
complete=0
cleanup_failed() {
    if [[ "$complete" -ne 1 ]]; then
        rm -rf -- "$backup"
    fi
}
trap cleanup_failed EXIT

docker compose exec -T postgres pg_dump -U rms -d rms -Fc > "$backup/postgres.dump"
docker compose exec -T backend tar -C /var/lib/rms/credentials -cf - . > "$backup/google-credentials.tar"
cp .env "$backup/deployment.env"
(
    cd "$backup"
    sha256sum postgres.dump google-credentials.tar deployment.env > SHA256SUMS
)
complete=1
trap - EXIT
echo "Backup written to $backup"
echo "Store a copy outside this server and verify restoration before relying on it."
