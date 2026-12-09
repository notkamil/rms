# Deployment guide

Use a versioned source checkout or release archive. Validate this procedure on the intended host before an operational event.

## Before the first start

- Use a Linux host with Docker Engine and Docker Compose 2.24.4 or newer (required by the proxy override).
- Choose one public hostname, for example `reg.example.com`, and point its DNS A/AAAA records to this host. Allow inbound TCP 80 and 443 if RMS will terminate HTTPS itself. The default stack owns those two ports. If they are occupied by an existing reverse proxy, use the proxy mode described below.
- Obtain the Google service-account JSON key and create the intended Google spreadsheets. Grant the service account Editor access to each file in Google. The admin will upload the key and connect the spreadsheets after installation; no Google credentials or spreadsheet IDs belong in `.env`.
- Check out the selected release version or unpack its source archive on the server. Keep that directory for updates. No local Rust, Node, Java, or PostgreSQL installation is needed.
- Ensure disk space for the database, Caddy certificates, images, and backups. Plan an external backup destination.

## First start

Run `./infra/deploy.sh reg.example.com` in the repository root. It creates a private `.env` with a random PostgreSQL password, builds the two application images, starts PostgreSQL, applies migrations, starts the backend and web server, and prints a single-use setup code valid for one hour. If the code expires before use, rerun `./infra/deploy.sh` to issue a fresh one. There is no default admin password.

Visit `https://reg.example.com`, create the first administrator, then upload the Google key in **Settings → General**. Connect BADGES and contests in the admin UI. Configure invitation words, approve each phone installation, and verify an end-to-end operation reaches its sheet. The backend readiness indicator only confirms the process and database, not Google delivery. Use the same HTTPS address on phones.

The default Compose stack exposes only Caddy on 80/443. PostgreSQL and backend stay on its internal Docker network. PostgreSQL data, Google credential, and HTTPS certificates are separate persistent Docker volumes. Do not use `docker compose down -v` unless deliberately destroying this installation.

## Existing reverse proxy

Run `./infra/deploy.sh reg.example.com --behind-proxy` on first start. This binds the RMS web service to `127.0.0.1:18080` over HTTP. Configure the existing proxy to serve `https://reg.example.com` and send all paths, including `/api/*` and `/health/*`, to `http://127.0.0.1:18080`. It must preserve the public Host and forward requests normally. The browser and phones always use the HTTPS address. To choose another local port, add `RMS_LOCAL_PORT=<port>` to the private `.env` before starting. Proxy-mode changes require editing `.env` and rerunning the script.

## Updates and checks

Keep `.env` and the Docker volumes. After replacing the release source, run `./infra/deploy.sh`; it rebuilds application images and applies pending migrations before serving. Back up before an update that changes database schema. Do not run two backend versions against one database during an update.

Useful commands from the repository root:

```sh
docker compose ps
docker compose logs --tail=100 backend web postgres
curl -fsS https://reg.example.com/health/ready
```

For proxy mode, add `-f compose.yaml -f compose.proxy.yaml` to Docker Compose commands that include the web service. Backend and PostgreSQL `exec` commands work with the base file.

## Backup and recovery boundary

Run `./infra/backup.sh /private/backup/location`. It writes a PostgreSQL custom-format dump, an archive of the uploaded Google credential, a copy of the private `.env`, and checksums into a mode-0700 directory. Protect and copy this directory off the host. A backup on the same host is not disaster recovery. Preserve Caddy's `caddy_data` volume if possible; losing it requires certificate reissuance but does not lose registration data.

Test restore on an isolated host and hostname. Verify `sha256sum -c SHA256SUMS` inside the backup directory. Use the saved `deployment.env` as the new private `.env`. Start the stack, then stop `backend` and `web` so they cannot write during restore. From the repository root, with the backup path substituted:

```sh
docker compose stop backend web
docker compose exec -T postgres pg_restore --clean --if-exists --no-owner -U rms -d rms < /private/backup/postgres.dump
docker compose run --rm --no-deps --entrypoint sh backend -c 'tar -C /var/lib/rms/credentials -xf -' < /private/backup/google-credentials.tar
docker compose up -d --wait
```

On an empty database, `pg_restore --clean` can report harmless missing-object notices, but any actual restore failure needs investigation before reopening access. In proxy mode, add `-f compose.yaml -f compose.proxy.yaml` to the Compose commands that start or stop `web`. Do not apply a backup over a live contest database. A PostgreSQL backup cannot include operations still stored only on a phone, nor does it back up Google Sheets. Before closing a shift, check each phone's unsent queue and Sheets delivery state.
