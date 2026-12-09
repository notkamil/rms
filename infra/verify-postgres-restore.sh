#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 BACKUP_FILE [--keep]" >&2
  echo "Restores only to a new, disposable database ending in _test." >&2
}

if [[ $# -lt 1 || $# -gt 2 || ( $# -eq 2 && "$2" != "--keep" ) ]]; then
  usage
  exit 2
fi

backup_file=$(realpath -- "$1")
if [[ ! -f "$backup_file" || ! -r "$backup_file" ]]; then
  echo "Backup file must exist and be readable: $backup_file" >&2
  exit 2
fi

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
compose=(docker compose -f "$repo_root/infra/compose.yaml")
if [[ -f "$repo_root/.env" ]]; then
  compose=(docker compose --env-file "$repo_root/.env" -f "$repo_root/infra/compose.yaml")
fi

"${compose[@]}" exec -T postgres pg_restore --list < "$backup_file" > /dev/null

restore_db="checkin_restore_$(date -u +%Y%m%d%H%M%S)_$$_test"
created=0
verified=0
keep=0
if [[ ${2:-} == --keep ]]; then keep=1; fi
cleanup() {
  if [[ $created -eq 1 && ( $verified -ne 1 || $keep -ne 1 ) ]]; then
    "${compose[@]}" exec -T postgres dropdb -U checkin --if-exists "$restore_db"
  fi
}
trap cleanup EXIT

"${compose[@]}" exec -T postgres createdb -U checkin -O checkin "$restore_db"
created=1
"${compose[@]}" exec -T postgres pg_restore \
  -U checkin -d "$restore_db" --no-owner --no-acl --exit-on-error < "$backup_file"

# A completed pg_restore alone is insufficient: query representative business,
# audit, and outbox tables to prove the restored schema is usable.
"${compose[@]}" exec -T postgres psql -U checkin -d "$restore_db" \
  -v ON_ERROR_STOP=1 -At <<'SQL'
SELECT 'contests=' || count(*) FROM contests;
SELECT 'teams=' || count(*) FROM teams;
SELECT 'registrations=' || count(*) FROM registrations;
SELECT 'client_operations=' || count(*) FROM client_operations;
SELECT 'registration_audit=' || count(*) FROM registration_audit;
SELECT 'sheets_outbox=' || count(*) FROM sheets_outbox;
SELECT 'badge_requests=' || count(*) FROM badge_requests;
SELECT 'badge_request_audit=' || count(*) FROM badge_request_audit;
SELECT 'badge_outbox=' || count(*) FROM badge_outbox;
SELECT 'badge_status_actions=' || count(*) FROM badge_status_actions;
DO $$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_constraint WHERE contype = 'f' AND NOT convalidated) THEN
    RAISE EXCEPTION 'restored database contains unvalidated foreign keys';
  END IF;
END
$$;
SQL

verified=1
if [[ $keep -eq 1 ]]; then
  echo "Verified restore kept in disposable database: $restore_db"
else
  "${compose[@]}" exec -T postgres dropdb -U checkin "$restore_db"
  created=0
  echo "Verified restore in disposable database: $restore_db (removed)"
fi
