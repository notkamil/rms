# RMS

RMS (Registration Management System) supports contest team check-in and badge requests. It has a Rust backend with PostgreSQL, an Android app, a React admin interface, and Google Sheets integration.

## Run on a server

The server needs Docker with Compose 2.24.4 or newer, a domain pointing to it, and inbound TCP ports 80 and 443. From a checked-out release:

```sh
./infra/deploy.sh reg.example.com
```

The command creates a private `.env` with a random database password, builds and starts the services, applies migrations, and prints a one-hour setup code. Open `https://reg.example.com` and create the first administrator. Then upload the Google service-account JSON in Settings, grant that account access to the intended spreadsheets in Google, and connect BADGES and contests through the admin interface. The server does not need spreadsheet IDs or JSON keys in its filesystem before startup.

If another reverse proxy already handles HTTPS on ports 80/443, use `./infra/deploy.sh reg.example.com --behind-proxy` and route that domain to `http://127.0.0.1:18080` on this server. Keep HTTPS at the public proxy. The address and mode are saved in `.env`; later updates use `./infra/deploy.sh` without arguments.

See the [deployment guide](docs/deployment.md) for prerequisites, updates, backups, restore, and checks. Verify DNS, HTTPS, Google Sheets delivery, and backup recovery on the intended server before an event.

## Components

- `backend/` — API and Google Sheets workers
- `admin/` — browser admin
- `android/` — volunteer app
- `compose.yaml` — PostgreSQL, backend, and HTTPS web entry point

## Android app

The Android app is distributed as a signed APK. Build it on a machine with JDK 17 and Android SDK 35; no Android tooling is needed on the server. See [Android release](docs/android-release.md) for signing, versioning, and installation. The app ID is `global.icpc.rms` and it connects to the server's HTTPS address.

## License

RMS is licensed under [Apache-2.0](LICENSE). The Android Material Symbols attribution and license are in [`android/licenses/`](android/licenses/).

## Checks

The CI workflow runs backend formatting, lint, unit and isolated PostgreSQL integration tests; admin typecheck, lint, tests and build; Android unit tests and debug/release builds; and deployment image builds. Local component checks can be run with `cargo test --locked` in `backend/`, `npm ci --legacy-peer-deps && npm test && npm run build` in `admin/`, and `./gradlew testDebugUnitTest assembleDebug assembleRelease` in `android/`. PostgreSQL integration tests need a separate test database. Live Google Sheets and a physical phone are checked manually.
