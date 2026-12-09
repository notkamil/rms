#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 BACKUP_DIRECTORY" >&2
  echo "BACKUP_DIRECTORY must be a host directory outside the PostgreSQL volume." >&2
}

if [[ $# -ne 1 ]]; then
  usage
  exit 2
fi

umask 077
backup_dir=$(realpath -- "$1")
if [[ ! -d "$backup_dir" || ! -w "$backup_dir" ]]; then
  echo "Backup directory must exist and be writable: $backup_dir" >&2
  exit 2
fi

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
compose=(docker compose -f "$repo_root/infra/compose.yaml")
if [[ -f "$repo_root/.env" ]]; then
  compose=(docker compose --env-file "$repo_root/.env" -f "$repo_root/infra/compose.yaml")
fi

timestamp=$(date -u +%Y%m%dT%H%M%SZ)
backup_file="$backup_dir/checkin-$timestamp-$$.dump"
temporary_file=$(mktemp "$backup_dir/.checkin-backup-XXXXXXXX.dump")
cleanup() { rm -f -- "$temporary_file"; }
trap cleanup EXIT

# The archive is written on the host, never into the PostgreSQL data volume.
"${compose[@]}" exec -T postgres pg_dump \
  -U checkin -d checkin --format=custom --no-owner --no-acl > "$temporary_file"

# Check that the stream is a readable PostgreSQL archive before publishing it.
"${compose[@]}" exec -T postgres pg_restore --list < "$temporary_file" > /dev/null

# link(2) refuses to replace an existing backup even if two runs choose one name.
ln -- "$temporary_file" "$backup_file"
echo "$backup_file"
