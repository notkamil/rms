use std::{collections::HashSet, env, net::SocketAddr, time::Duration};

use sqlx::Row;
use sqlx::postgres::PgPoolOptions;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if !(args.is_empty()
        || args == ["migrate"]
        || args == ["deliver-checkin-once"]
        || args == ["deliver-badges-once"]
        || args == ["migrate-test-badges"]
        || (args.len() == 3 && args[0] == "migrate-test-badges" && args[1] == "--apply")
        || args == ["migrate-test-badge-attribution"]
        || (args.len() == 3 && args[0] == "migrate-test-badge-attribution" && args[1] == "--apply")
        || args == ["bootstrap-admin"]
        || args == ["initial-setup-code"]
        || (args.len() == 2 && args[0] == "import-checkin")
        || (args.len() == 4 && args[0] == "import-checkin" && args[2] == "--apply"))
    {
        return Err(
            "usage: icpc-check-in-backend [migrate | initial-setup-code | bootstrap-admin | import-checkin CONFIG.json [--apply SOURCE_DIGEST] | deliver-checkin-once | deliver-badges-once | migrate-test-badges [--apply SOURCE_DIGEST] | migrate-test-badge-attribution [--apply SOURCE_DIGEST]]".into(),
        );
    }

    let database_url = env::var("DATABASE_URL")?;
    if args.first().is_some_and(|arg| arg == "migrate") {
        let pool = PgPoolOptions::new().connect(&database_url).await?;
        icpc_check_in_backend::migrate(&pool).await?;
        println!("Database migrations applied");
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "bootstrap-admin") {
        let username = env::var("ADMIN_BOOTSTRAP_USERNAME")?;
        let password_file = env::var("ADMIN_BOOTSTRAP_PASSWORD_FILE")?;
        let password = std::fs::read_to_string(password_file)?;
        let password = password.trim_end_matches(['\r', '\n']);
        let pool = PgPoolOptions::new().connect(&database_url).await?;
        icpc_check_in_backend::migrate(&pool).await?;
        icpc_check_in_backend::admin_auth::bootstrap_admin(&pool, &username, password).await?;
        println!("Superadmin created");
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "initial-setup-code") {
        let pool = PgPoolOptions::new().connect(&database_url).await?;
        icpc_check_in_backend::migrate(&pool).await?;
        let code = icpc_check_in_backend::admin_auth::issue_initial_setup_code(&pool).await?;
        println!("Initial setup code (expires in 1 hour): {code}");
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "migrate-test-badges") {
        let allowed = env::var("BADGES_TEST_SPREADSHEET_ID")?;
        let credential = env::var("GOOGLE_SERVICE_ACCOUNT_FILE")?;
        let expected = args.get(2).map(String::as_str);
        let plan = icpc_check_in_backend::badge_sheet_migration::migrate_live(
            &allowed,
            &allowed,
            0,
            &credential,
            expected,
        )
        .await?;
        println!(
            "TEST BADGES rows: {}; already migrated: {}; status cells: {}; source digest: {}",
            plan.row_count,
            plan.already_migrated,
            plan.status_cells.len(),
            plan.digest
        );
        if expected.is_some() {
            let pool = PgPoolOptions::new().connect(&database_url).await?;
            icpc_check_in_backend::migrate(&pool).await?;
            let (binding, imported) =
                icpc_check_in_backend::badge_sheet_migration::finalize_test_migration(
                    &pool,
                    &allowed,
                    &allowed,
                    0,
                    &credential,
                )
                .await?;
            println!("TEST BADGES binding: {binding}; historical rows imported: {imported}");
        }
        return Ok(());
    }
    if args
        .first()
        .is_some_and(|arg| arg == "migrate-test-badge-attribution")
    {
        let allowed = env::var("BADGES_TEST_SPREADSHEET_ID")?;
        let credential = env::var("GOOGLE_SERVICE_ACCOUNT_FILE")?;
        let pool = PgPoolOptions::new().connect(&database_url).await?;
        let expected = args.get(2).map(String::as_str);
        let (digest, rows, final_count) =
            icpc_check_in_backend::badge_sheet_migration::migrate_attribution_live(
                &pool,
                &allowed,
                &allowed,
                0,
                &credential,
                expected,
            )
            .await?;
        if expected.is_some() {
            println!(
                "TEST BADGES attribution verified for {rows} rows; historical rows imported: {final_count}"
            );
        } else {
            println!(
                "TEST BADGES rows: {rows}; missing attribution columns: {final_count}; source digest: {digest}"
            );
        }
        return Ok(());
    }
    if args
        .first()
        .is_some_and(|arg| arg == "deliver-checkin-once")
    {
        let allowed_id = env::var("CHECKIN_TEST_SPREADSHEET_ID")?;
        let credential_path = env::var("GOOGLE_SERVICE_ACCOUNT_FILE")?;
        let pool = PgPoolOptions::new().connect(&database_url).await?;
        icpc_check_in_backend::migrate(&pool).await?;
        let processed = icpc_check_in_backend::checkin_outbox::process_one_google(
            &pool,
            &allowed_id,
            &credential_path,
        )
        .await?;
        println!("CHECK-IN outbox item processed: {processed}");
        return Ok(());
    }
    if args == ["deliver-badges-once"] {
        let allowed_id = env::var("BADGES_TEST_SPREADSHEET_ID")?;
        let credential_path = env::var("GOOGLE_SERVICE_ACCOUNT_FILE")?;
        let pool = PgPoolOptions::new().connect(&database_url).await?;
        icpc_check_in_backend::migrate(&pool).await?;
        let processed = icpc_check_in_backend::badge_outbox::process_one_google(
            &pool,
            &allowed_id,
            &credential_path,
        )
        .await?;
        println!("BADGES outbox item processed: {processed}");
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "import-checkin") {
        let config_text = std::fs::read_to_string(&args[1])?;
        let config: icpc_check_in_backend::import::ImportConfig =
            serde_json::from_str(&config_text)?;
        let allowed = env::var("CHECKIN_TEST_SPREADSHEET_ID")?;
        let id = icpc_check_in_backend::sheets::spreadsheet_id(&config, &allowed)?;
        let credential_path = env::var("GOOGLE_SERVICE_ACCOUNT_FILE")?;
        let rows = icpc_check_in_backend::sheets::read_checkin(&config, &allowed, &credential_path)
            .await?;
        let teams = icpc_check_in_backend::import::parse_rows(&rows, &config.columns)
            .map_err(|errors| errors.join("\n"))?;
        let pool = PgPoolOptions::new().connect(&database_url).await?;
        let apply = args.len() == 4;
        if apply && args[3] != icpc_check_in_backend::import::source_digest(&config, &teams) {
            return Err(
                "CHECK-IN changed after dry-run; inspect a new dry-run before applying".into(),
            );
        }
        let summary =
            icpc_check_in_backend::team_store::import_teams(&pool, &config, &id, &teams, apply)
                .await?;
        println!("{}", serde_json::to_string_pretty(&summary)?);
        println!(
            "{}",
            if apply {
                "Import applied"
            } else {
                "Dry run only; pass --apply SOURCE_DIGEST to import"
            }
        );
        return Ok(());
    }

    let listen_addr: SocketAddr = env::var("LISTEN_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8080".to_owned())
        .parse()?;

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(2))
        .connect_lazy(&database_url)?;
    let listener = tokio::net::TcpListener::bind(listen_addr).await?;
    icpc_check_in_backend::ops_logging::event("info", "backend", "listening");
    let managed_credential = env::var("GOOGLE_CREDENTIAL_STORE").ok();
    let dev_token = if managed_credential.is_none()
        && env::var("ENABLE_UNSAFE_DEV_API").as_deref() == Ok("1")
    {
        env::var("DEV_API_TOKEN")
            .ok()
            .filter(|token| !token.is_empty())
    } else {
        None
    };
    if let Some(path) = managed_credential.clone() {
        let pool = pool.clone();
        tokio::spawn(async move {
            let mut checkin_workers = HashSet::new();
            let mut badge_workers = HashSet::new();
            loop {
                if std::path::Path::new(&path).is_file() {
                    match sqlx::query("SELECT spreadsheet_id, 'checkin' AS kind FROM checkin_bindings UNION ALL SELECT spreadsheet_id, 'badges' AS kind FROM badge_sheets")
                        .fetch_all(&pool).await {
                        Ok(rows) => for row in rows {
                            let id: String = row.get("spreadsheet_id");
                            let kind: String = row.get("kind");
                            if kind == "checkin" && checkin_workers.insert(id.clone()) {
                                tokio::spawn(icpc_check_in_backend::event_export::run_worker(pool.clone(), id.clone(), path.clone()));
                                tokio::spawn(icpc_check_in_backend::checkin_outbox::run_worker(pool.clone(), id, path.clone()));
                            } else if kind == "badges" && badge_workers.insert(id.clone()) {
                                tokio::spawn(icpc_check_in_backend::badge_outbox::run_worker(pool.clone(), id, path.clone()));
                            }
                        },
                        Err(_) => icpc_check_in_backend::ops_logging::event("error", "sheets_worker", "bindings_unavailable"),
                    }
                }
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        });
    } else if let (Ok(allowed_id), Ok(credential_path)) = (
        env::var("CHECKIN_TEST_SPREADSHEET_ID"),
        env::var("GOOGLE_SERVICE_ACCOUNT_FILE"),
    ) {
        tokio::spawn(icpc_check_in_backend::event_export::run_worker(
            pool.clone(),
            allowed_id.clone(),
            credential_path.clone(),
        ));
        tokio::spawn(icpc_check_in_backend::checkin_outbox::run_worker(
            pool.clone(),
            allowed_id,
            credential_path,
        ));
    }
    if managed_credential.is_none()
        && let (Ok(allowed_id), Ok(credential_path)) = (
            env::var("BADGES_TEST_SPREADSHEET_ID"),
            env::var("GOOGLE_SERVICE_ACCOUNT_FILE"),
        )
    {
        tokio::spawn(icpc_check_in_backend::badge_outbox::run_worker(
            pool.clone(),
            allowed_id,
            credential_path,
        ));
    }
    tokio::spawn(icpc_check_in_backend::operation_intake::run_worker(
        pool.clone(),
    ));
    let mut admin_config =
        icpc_check_in_backend::admin_auth::AdminConfig::from_origin(env::var("ADMIN_ORIGIN").ok())?
            .with_test_sheets(
                env::var("CHECKIN_TEST_SPREADSHEET_ID").ok(),
                env::var("BADGES_TEST_SPREADSHEET_ID").ok(),
                env::var("GOOGLE_SERVICE_ACCOUNT_FILE").ok(),
            );
    if let Some(path) = managed_credential {
        admin_config = admin_config.with_managed_credentials(path);
    }
    axum::serve(
        listener,
        icpc_check_in_backend::app_with_config(pool, dev_token, admin_config),
    )
    .await?;
    Ok(())
}
