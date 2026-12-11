#[path = "support/team_fixture.rs"]
mod team_fixture;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    admin_auth::AdminConfig, app_with_config, change_feed, migrate, operation_intake,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://admin.example.test";
struct Fixture {
    app: Router,
    pool: PgPool,
    cookie: String,
    csrf: String,
    contest: Uuid,
    team: Uuid,
    device: Uuid,
}

impl Fixture {
    async fn new() -> Self {
        let pool = team_fixture::legacy_database().await;
        migrate(&pool).await.unwrap();
        let app = app_with_config(
            pool.clone(),
            None,
            AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
        );
        let login = app
            .clone()
            .oneshot(
                Request::post("/api/admin/login")
                    .header("Origin", ORIGIN)
                    .header("Content-Type", "application/json")
                    .body(Body::from(
                        json!({"username":"legacy","password":"correct horse battery staple"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let cookie = login.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let body: Value =
            serde_json::from_slice(&to_bytes(login.into_body(), 4096).await.unwrap()).unwrap();
        let csrf = body["csrf_token"].as_str().unwrap().to_owned();
        let (contest,team,device)=sqlx::query_as("SELECT t.contest_id,t.id,i.id FROM teams t CROSS JOIN registrar_installations i WHERE number='005' AND public_code='1111' LIMIT 1").fetch_one(&pool).await.unwrap();
        Self {
            app,
            pool,
            cookie,
            csrf,
            contest,
            team,
            device,
        }
    }
    fn root(&self) -> String {
        format!("/api/contests/{}/teams/{}", self.contest, self.team)
    }
    async fn request(&self, path: &str, auth: &str, body: Option<&Value>, expected: u16) -> Value {
        let mut req = Request::builder()
            .method(if body.is_some() { "POST" } else { "GET" })
            .uri(path)
            .header("Origin", ORIGIN)
            .header("Content-Type", "application/json");
        if auth == "admin" {
            req = req
                .header("Cookie", &self.cookie)
                .header("X-CSRF-Token", &self.csrf)
        } else if auth == "no-csrf" {
            req = req.header("Cookie", &self.cookie)
        } else {
            req = req.header("Authorization", format!("Bearer {}", auth.repeat(64)))
        }
        let response = self
            .app
            .clone()
            .oneshot(
                req.body(Body::from(body.map(Value::to_string).unwrap_or_default()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let data = to_bytes(response.into_body(), 4_000_000).await.unwrap();
        assert_eq!(
            status,
            StatusCode::from_u16(expected).unwrap(),
            "{path} {}",
            String::from_utf8_lossy(&data)
        );
        if data.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&data).unwrap()
        }
    }
    async fn action(&self, auth: &str, body: &Value, expected: u16) -> Value {
        let path = format!("{}/actions", self.root());
        let path = if auth == "admin" || auth == "no-csrf" {
            path.replace("/api/", "/api/admin/")
        } else {
            path
        };
        self.request(&path, auth, Some(body), expected).await
    }
    async fn state(&self) -> Value {
        let path = format!("{}/state", self.root().replace("/api/", "/api/admin/"));
        self.request(&path, "admin", None, 200).await
    }
    fn registration(&self) -> Value {
        json!({"operation_id":Uuid::new_v4(),"installation_id":self.device,"source_revision":3,"base_version":0,"organizer_comment_ack":false})
    }
}

fn decision(kind: &str, observed: i64, reason: &str) -> Value {
    json!({"operation_id":Uuid::new_v4(),"kind":kind,"observed_sequence":observed,"reason":reason,"confirmed":true})
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17"]
async fn only_confirmed_admin_decisions_gate_new_registrations_and_replay_independently() {
    let f = Fixture::new().await;
    let reg = format!("{}/registrations", f.root());
    let ban = decision("disqualification.apply", 0, "  Eligibility  ");
    f.action("no-csrf", &ban, 403).await;
    f.action("1", &ban, 403).await;
    let mut invalid = decision("disqualification.apply", 0, " ");
    f.action("admin", &invalid, 422).await;
    invalid = decision("disqualification.apply", 0, "Missing signature");
    invalid["confirmed"] = json!(false);
    f.action("admin", &invalid, 422).await;
    let queued = f.registration();
    let batch = json!({"operations":[{"operation_id":queued["operation_id"],"installation_id":f.device,"team_id":f.team,"kind":"registration.confirm","payload":queued}]});
    let receipt = f
        .request(
            &format!("/api/contests/{}/operations/batch", f.contest),
            "1",
            Some(&batch),
            200,
        )
        .await;
    assert_eq!(receipt["results"][0]["state"], "queued");
    let cursor = change_feed::position(&f.pool).await.unwrap();
    let accepted = f.action("admin", &ban, 200).await;
    assert_eq!(accepted["sequence"], 1);
    assert_eq!(accepted, f.action("admin", &ban, 200).await);
    let feed = change_feed::page(&f.pool, f.contest, cursor, 100)
        .await
        .unwrap();
    assert_eq!(feed.events.len(), 1);
    assert_eq!(feed.events[0].kind, "disqualification.apply");
    assert!(feed.events[0].registration_version.is_none());
    assert!(operation_intake::process_one(&f.pool).await.unwrap());
    let processed = operation_intake::status(
        &f.pool,
        f.device,
        serde_json::from_value(queued["operation_id"].clone()).unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        processed.result.unwrap().reason.as_deref(),
        Some("team_disqualified")
    );
    let old = f.registration();
    let denial = f.request(&reg, "1", Some(&old), 422).await;
    assert_eq!(denial["reason"], "team_disqualified");
    let state = f.state().await;
    assert!(state["registration_id"].is_null());
    assert_eq!(state["active_disqualification"]["reason"], "Eligibility");
    assert_eq!(
        state["active_disqualification"]["actor_name"],
        "admin:legacy"
    );
    f.action("admin", &decision("disqualification.lift", 1, "\n"), 422)
        .await;
    f.action(
        "admin",
        &decision("disqualification.lift", 1, "Appeal upheld"),
        200,
    )
    .await;
    assert_eq!(denial, f.request(&reg, "1", Some(&old), 422).await);
    let confirm = f.registration();
    let registered = f.request(&reg, "1", Some(&confirm), 200).await;
    assert_eq!(registered["status"], "REGISTRED");
    f.action(
        "admin",
        &decision("disqualification.apply", 3, "Second decision"),
        200,
    )
    .await;
    assert_eq!(registered, f.request(&reg, "1", Some(&confirm), 200).await);
    let edit = json!({"operation_id":Uuid::new_v4(),"installation_id":f.device,"base_version":1,"free_comment":"Correction"});
    assert_eq!(
        f.request(&format!("{reg}/comment"), "1", Some(&edit), 200)
            .await["version"],
        2
    );
    let states = f
        .request(
            &format!("/api/contests/{}/team-states", f.contest),
            "1",
            None,
            200,
        )
        .await;
    let card = states["teams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["team_id"] == f.team.to_string())
        .unwrap();
    assert_eq!(card["last_sequence"], 5);
    assert_eq!(card["registration_version"], 2);
    assert_eq!(card["active_disqualification"]["reason"], "Second decision");
    let replay = icpc_check_in_backend::team_replay::replay(&mut f.pool.acquire().await.unwrap())
        .await
        .unwrap();
    let projection = &replay[&(f.contest, f.team)];
    assert_eq!(
        projection.active_disqualification.as_ref().unwrap().payload["reason"],
        "Second decision"
    );
    assert_eq!(projection.registration.as_ref().unwrap().version, 2);
    assert_eq!(card["history"][1]["reason"], "Appeal upheld");
    assert_eq!(card["history"][1]["kind"], "disqualification.lifted");
}

fn mark(observed: i64, unregistered: bool, repeat: bool) -> Value {
    json!({"operation_id":Uuid::new_v4(),"kind":"admission.mark","observed_sequence":observed,
           "confirm_unregistered":unregistered,"confirm_repeat":repeat})
}

impl Fixture {
    async fn enable(&self) {
        self.request(
            &format!(
                "/api/admin/contests/{}/hall-admission/activate",
                self.contest
            ),
            "admin",
            Some(&json!({})),
            200,
        )
        .await;
    }
    async fn privileges(&self, public_code: &str, permissions: &[&str]) {
        sqlx::query("UPDATE contest_access_grants g SET permissions=$1,revoked_at=NULL,revoked_by=NULL
           FROM registrar_installations i WHERE i.id=g.installation_id AND g.contest_id=$2 AND i.public_code=$3")
          .bind(permissions).bind(self.contest).bind(public_code).execute(&self.pool).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17"]
async fn administrator_sees_all_admission_exceptions_and_a_subsequent_ban_keeps_the_passage() {
    let f = Fixture::new().await;
    let inactive = mark(0, true, false);
    assert_eq!(
        f.action("admin", &inactive, 422).await["reason"],
        "hall_admission_disabled"
    );
    f.enable().await;
    assert_eq!(
        f.action("admin", &inactive, 422).await["reason"],
        "hall_admission_disabled"
    );
    assert_eq!(
        f.action("admin", &mark(0, false, false), 422).await["reason"],
        "confirm_unregistered_required"
    );
    let first = mark(0, true, false);
    let saved = f.action("admin", &first, 200).await;
    assert_eq!(saved["sequence"], 1);
    assert_eq!(
        f.action("admin", &mark(1, true, false), 422).await["reason"],
        "confirm_repeat_required"
    );
    assert_eq!(
        f.action("admin", &mark(1, false, true), 422).await["reason"],
        "confirm_unregistered_required"
    );
    let repeated = mark(1, true, true);
    assert_eq!(f.action("admin", &repeated, 200).await["sequence"], 2);
    let card = f.state().await;
    assert!(card["registration_id"].is_null());
    assert_eq!(card["latest_admission"]["actor_name"], "admin:legacy");
    assert_eq!(card["latest_admission"]["sequence"], 2);
    assert_eq!(card["latest_admission"]["source"], "exception");
    assert_eq!(
        card["latest_admission"]["warnings"],
        json!(["unregistered", "repeat"])
    );
    let mut ban = decision("disqualification.apply", 2, "Invalid badge");
    ban["operation_id"] = first["operation_id"].clone();
    assert_eq!(
        f.action("admin", &ban, 409).await["reason"],
        "operation_id_reused"
    );
    ban["operation_id"] = json!(Uuid::new_v4());
    f.action("admin", &ban, 200).await;
    let denied = f.action("admin", &mark(3, true, true), 422).await;
    assert_eq!(denied["reason"], "team_disqualified");
    assert_eq!(denied["disqualification_reason"], "Invalid badge");
    assert_eq!(f.action("admin", &first, 200).await, saved);
    assert_eq!(
        f.state().await["latest_admission"],
        card["latest_admission"]
    );
    let flags:(bool,bool,bool)=sqlx::query_as("SELECT admission_id IS NOT NULL, has_violation,
        EXISTS(SELECT 1 FROM sheets_outbox WHERE team_id=$1) FROM team_action_state WHERE team_id=$1")
        .bind(f.team).fetch_one(&f.pool).await.unwrap();
    assert_eq!(flags, (true, false, false));
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17"]
async fn concurrent_device_marks_preserve_server_order_and_retries_survive_permission_changes() {
    let f = Fixture::new().await;
    f.enable().await;
    let reg = format!("{}/registrations", f.root());
    f.request(&reg, "1", Some(&f.registration()), 200).await;
    f.privileges("2222", &["hall_admission"]).await;
    let mut one = mark(1, false, false);
    let mut two = mark(1, false, false);
    one["occurred_at_ms"] = json!(5000);
    two["occurred_at_ms"] = json!(1000);
    let (a, b) = tokio::join!(f.action("1", &one, 200), f.action("2", &two, 200));
    let mut sequences = vec![a["sequence"].clone(), b["sequence"].clone()];
    sequences.sort_by_key(|s| s.as_i64());
    assert_eq!(sequences, vec![json!(2), json!(3)]);
    let state = f.state().await;
    assert_eq!(state["registration_version"], 1);
    assert_eq!(state["latest_admission"]["sequence"], 3);
    assert_eq!(
        state["latest_admission"]["occurred_at_ms"],
        if a["sequence"] == 3 { 5000 } else { 1000 }
    );
    assert_eq!(state["history"][1]["source"], "action");
    assert_eq!(state["history"][2]["source"], "action");
    f.privileges("1111", &["registration"]).await;
    one["offline_passage"] = json!(true);
    assert_eq!(f.action("1", &one, 200).await, a);
    let disallowed = mark(3, false, true);
    assert_eq!(
        f.action("1", &disallowed, 403).await["reason"],
        "hall_admission_permission_required"
    );
    f.privileges("1111", &["registration", "hall_admission"])
        .await;
    assert_eq!(
        f.action("1", &disallowed, 403).await["reason"],
        "hall_admission_permission_required"
    );
    let edit = json!({"operation_id":Uuid::new_v4(),"installation_id":f.device,"base_version":1,"free_comment":"Delayed after admission"});
    assert_eq!(
        f.request(&format!("{reg}/comment"), "1", Some(&edit), 200)
            .await["version"],
        2
    );
    assert_eq!(f.state().await["last_sequence"], 4);
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17"]
async fn an_offline_fact_only_overrides_an_unseen_disqualification() {
    let f = Fixture::new().await;
    f.enable().await;
    f.action(
        "admin",
        &decision("disqualification.apply", 0, "Review"),
        200,
    )
    .await;
    let mut known = mark(1, true, false);
    known["offline_passage"] = json!(true);
    assert_eq!(
        f.action("1", &known, 422).await["reason"],
        "team_disqualified"
    );
    let mut online = mark(0, true, false);
    online["occurred_at_ms"] = json!(1234);
    let before = change_feed::position(&f.pool).await.unwrap();
    let rejected = f.action("1", &online, 422).await;
    assert_eq!(rejected["reason"], "team_disqualified");
    // The server responded, but neither response reached the phone. The
    // volunteer then confirmed an actual passage and delivery raced a retry.
    assert_eq!(f.action("1", &online, 422).await, rejected);
    let mut offline = online.clone();
    offline["offline_passage"] = json!(true);
    let (receipt, retry) = tokio::join!(f.action("1", &offline, 200), f.action("1", &offline, 200));
    assert_eq!(receipt, retry);
    assert_eq!(receipt["sequence"], 2);
    assert_eq!(f.action("1", &online, 422).await, rejected);
    let feed = change_feed::page(&f.pool, f.contest, before, 100)
        .await
        .unwrap();
    assert_eq!(feed.events.len(), 2);
    assert_eq!(feed.events[0].outcome, "rejected");
    assert_eq!(
        feed.events[0].operation_id.unwrap().to_string(),
        online["operation_id"]
    );
    assert_eq!(feed.events[1].kind, "admission.mark");
    assert_eq!(feed.events[1].outcome, "accepted");
    assert!(feed.events[1].operation_id.is_none());
    assert_eq!(f.dashboard().await["admitted_teams"], 1);
    let history = f.state().await["history"].as_array().unwrap().clone();
    assert_eq!(
        history
            .iter()
            .filter(|e| e["kind"] == "admission.marked")
            .count(),
        1
    );
    let original = history
        .iter()
        .find(|e| e["id"] == online["operation_id"])
        .unwrap();
    assert_eq!(original["source"], "service");
    assert_eq!(original["after_state"], rejected);
    let position = change_feed::position(&f.pool).await.unwrap();
    assert_eq!(f.action("1", &offline, 200).await, receipt);
    f.assert_incident(true).await;
    assert_eq!(change_feed::position(&f.pool).await.unwrap(), position);
    let state = f.state().await;
    assert_eq!(state["active_disqualification"]["reason"], "Review");
    let original_ban = &state["active_disqualification"]["id"];
    assert_eq!(
        state["latest_admission"]["disqualification_id"],
        *original_ban
    );
    assert_eq!(
        state["latest_admission"]["actor_name"],
        "Registrar 1111#1111"
    );
    assert_eq!(
        state["active_disqualification"]["actor_name"],
        "admin:legacy"
    );
    assert!(
        state["latest_admission"]["received_at_ms"]
            .as_i64()
            .unwrap()
            > 1234
    );
    assert_eq!(state["latest_admission"]["occurred_at_ms"], 1234);
    assert_eq!(
        state["latest_admission"]["warnings"],
        json!(["unregistered", "disqualified_offline"])
    );
    let violation: bool =
        sqlx::query_scalar("SELECT has_violation FROM team_action_state WHERE team_id=$1")
            .bind(f.team)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert!(violation);
    f.action(
        "admin",
        &decision("disqualification.lift", 2, "Appeal"),
        200,
    )
    .await;
    f.assert_incident(false).await;
    f.action(
        "admin",
        &decision("disqualification.apply", 3, "Different decision"),
        200,
    )
    .await;
    f.assert_incident(false).await;
    let updated = f.state().await;
    assert_ne!(updated["active_disqualification"]["id"], *original_ban);
    assert_eq!(
        updated["latest_admission"]["disqualification_id"],
        *original_ban
    );
    // The device can have advanced its cache past the submitted snapshot
    // before this response arrives. Tie the ban to the server's actual state.
    let stale = mark(0, true, false);
    let denied = f.action("1", &stale, 422).await;
    assert_eq!(denied["disqualification_reason"], "Different decision");
    assert_eq!(denied["sequence"], 4);
    let violation: bool =
        sqlx::query_scalar("SELECT has_violation FROM team_action_state WHERE team_id=$1")
            .bind(f.team)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert!(!violation);
    known["operation_id"] = json!(Uuid::new_v4());
    assert_eq!(
        f.action("1", &known, 422).await["reason"],
        "team_disqualified"
    );
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17"]
async fn cancellation_clears_all_marks_and_late_offline_facts_never_replace_a_new_passage() {
    let f = Fixture::new().await;
    f.enable().await;
    f.request(
        &format!("{}/registrations", f.root()),
        "1",
        Some(&f.registration()),
        200,
    )
    .await;
    let initial = mark(1, false, false);
    let saved = f.action("1", &initial, 200).await;
    f.action("admin", &mark(2, false, true), 200).await;
    f.action("admin", &decision("admission.cancel", 3, "  "), 422)
        .await;
    let cancel = decision("admission.cancel", 3, "Wrong team");
    f.action("1", &cancel, 403).await;
    let before = change_feed::position(&f.pool).await.unwrap();
    let receipt = f.action("admin", &cancel, 200).await;
    assert_eq!(receipt["sequence"], 4);
    assert_eq!(receipt, f.action("admin", &cancel, 200).await);
    assert_eq!(saved, f.action("1", &initial, 200).await);
    let feed = change_feed::page(&f.pool, f.contest, before, 100)
        .await
        .unwrap();
    assert_eq!(feed.events.len(), 1);
    assert_eq!(feed.events[0].kind, "admission.cancel");
    let states = f
        .request(
            &format!("/api/contests/{}/team-states", f.contest),
            "1",
            None,
            200,
        )
        .await;
    let state = states["teams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["team_id"] == f.team.to_string())
        .unwrap();
    assert_eq!(states["hall_admission_enabled"], true);
    assert_eq!(state["registration_version"], 1);
    assert!(state["latest_admission"].is_null());
    assert_eq!(state["history"][3]["actor_name"], "admin:legacy");
    assert_eq!(state["history"][3]["reason"], "Wrong team");
    assert_eq!(state["history"][3]["kind"], "admission.cancelled");
    let mut online = mark(1, false, false);
    online["occurred_at_ms"] = json!(1_999_999_999_999_i64);
    let denied = f.action("1", &online, 409).await;
    assert_eq!(denied["reason"], "stale_team_state");
    let mut late = online.clone();
    late["offline_passage"] = json!(true);
    let late_receipt = f.action("1", &late, 200).await;
    assert_eq!(late_receipt["late"], true);
    assert_eq!(late_receipt, f.action("1", &late, 200).await);
    assert_eq!(denied, f.action("1", &online, 409).await);
    assert_eq!(f.dashboard().await["admitted_teams"], 0);
    let card = f.state().await;
    assert_eq!(card["history"][4]["late"], true);
    assert_eq!(card["last_sequence"], 5);
    assert!(card["latest_admission"].is_null());
    let replay = icpc_check_in_backend::team_replay::replay(&mut f.pool.acquire().await.unwrap())
        .await
        .unwrap();
    assert!(replay[&(f.contest, f.team)].latest_admission.is_none());
    let mut fresh = mark(5, false, false);
    fresh["occurred_at_ms"] = json!(456);
    f.action("1", &fresh, 200).await;
    late["operation_id"] = json!(Uuid::new_v4());
    f.action("1", &late, 200).await;
    let card = f.state().await;
    assert_eq!(card["latest_admission"]["sequence"], 6);
    assert_eq!(
        card["latest_admission"]["actor_name"],
        "Registrar 1111#1111"
    );
    assert_eq!(card["latest_admission"]["occurred_at_ms"], 456);
    let projection: (Uuid, i64) = sqlx::query_as(
        "SELECT admission_id,cancellation_sequence FROM team_action_state WHERE team_id=$1",
    )
    .bind(f.team)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(projection.0.to_string(), card["latest_admission"]["id"]);
    assert_eq!(projection.1, 4);
    let replay = icpc_check_in_backend::team_replay::replay(&mut f.pool.acquire().await.unwrap())
        .await
        .unwrap();
    let last = replay[&(f.contest, f.team)]
        .latest_admission
        .as_ref()
        .unwrap();
    assert_eq!(last.id, projection.0);
    assert_eq!(last.actor_id, f.device);
    assert_eq!(last.occurred_at_ms, 456);
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17"]
async fn cancellation_keeps_the_ban_and_clears_only_the_active_incident() {
    let f = Fixture::new().await;
    f.enable().await;
    f.action(
        "admin",
        &decision("disqualification.apply", 0, "Eligibility"),
        200,
    )
    .await;
    let mut offline = mark(0, true, false);
    offline["offline_passage"] = json!(true);
    f.action("1", &offline, 200).await;
    let state = f.state().await;
    f.assert_incident(true).await;
    assert_eq!(
        state["latest_admission"]["disqualification_id"],
        state["active_disqualification"]["id"]
    );
    f.action("admin", &decision("admission.cancel", 2, "Resolved"), 200)
        .await;
    f.assert_incident(false).await;
    offline["operation_id"] = json!(Uuid::new_v4());
    assert_eq!(f.action("1", &offline, 200).await["late"], true);
    let state = f.state().await;
    f.assert_incident(false).await;
    assert_eq!(state["active_disqualification"]["reason"], "Eligibility");
    assert!(state["latest_admission"].is_null());
    assert_eq!(
        state["history"][1]["disqualification_id"],
        state["active_disqualification"]["id"]
    );
    let late = &state["history"][3];
    assert_eq!(late["late"], true);
    assert_eq!(late["warnings"], json!(["unregistered", "late"]));
    assert_eq!(
        late["disqualification_id"],
        state["active_disqualification"]["id"]
    );
    let replay = icpc_check_in_backend::team_replay::replay(&mut f.pool.acquire().await.unwrap())
        .await
        .unwrap();
    let projection = &replay[&(f.contest, f.team)];
    assert!(projection.latest_admission.is_none());
    assert_eq!(
        projection
            .active_disqualification
            .as_ref()
            .unwrap()
            .id
            .to_string(),
        late["disqualification_id"]
    );
    let active: bool =
        sqlx::query_scalar("SELECT has_violation FROM team_action_state WHERE team_id=$1")
            .bind(f.team)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert!(!active);
}

impl Fixture {
    async fn assert_incident(&self, expected: bool) {
        let team_id = self.team.to_string();
        assert_eq!(
            self.dashboard().await["teams_with_violation"],
            u8::from(expected)
        );
        assert_eq!(
            self.teams().await["team_states"][&team_id]["has_violation"],
            expected
        );
        assert_eq!(self.state().await["has_violation"], expected);
        let mobile = self
            .request(
                &format!("/api/contests/{}/team-states", self.contest),
                "1",
                None,
                200,
            )
            .await;
        let team = mobile["teams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["team_id"] == team_id)
            .unwrap();
        assert_eq!(team["has_violation"], expected);
        let replay =
            icpc_check_in_backend::team_replay::replay(&mut self.pool.acquire().await.unwrap())
                .await
                .unwrap();
        assert_eq!(replay[&(self.contest, self.team)].has_violation, expected);
    }

    async fn dashboard(&self) -> Value {
        let response = self
            .request(
                &format!("/api/admin/dashboard?contest_id={}", self.contest),
                "admin",
                None,
                200,
            )
            .await;
        let contests = response["contests"].as_array().unwrap();
        assert_eq!(contests.len(), 1);
        assert_eq!(contests[0]["id"], self.contest.to_string());
        contests[0].clone()
    }

    async fn teams(&self) -> Value {
        self.request(
            &format!("/api/admin/contests/{}/teams", self.contest),
            "admin",
            None,
            200,
        )
        .await
    }
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17"]
async fn dashboard_counts_match_current_team_membership_after_repeats_cancellation_and_registration()
 {
    let mut f = Fixture::new().await;
    // Rounds A and B already contain these same team numbers.
    let contest = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1,'Final')")
        .bind(contest)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping)
        SELECT $1,'TEST_FINAL',0,'https://example.invalid/final',column_mapping FROM checkin_bindings LIMIT 1")
        .bind(contest).execute(&f.pool).await.unwrap();
    sqlx::query(
        "INSERT INTO teams (id,contest_id,number,source_revision)
        SELECT gen_random_uuid(), $1, lpad(n::text,3,'0'),1 FROM generate_series(1,120) n",
    )
    .bind(contest)
    .execute(&f.pool)
    .await
    .unwrap();
    f.contest = contest;
    f.enable().await;
    let teams: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM teams WHERE contest_id=$1 ORDER BY number")
            .bind(contest)
            .fetch_all(&f.pool)
            .await
            .unwrap();
    let register = |team| {
        let before = icpc_check_in_backend::registration_conflicts::RegistrationSnapshot::empty(1);
        let mut after = before.clone();
        after.version = 1;
        (
            format!("/api/admin/contests/{contest}/teams/{team}/registration"),
            json!({"operation_id":Uuid::new_v4(),"before":before,"after":after}),
        )
    };
    for (i, team) in teams.iter().copied().enumerate() {
        f.team = team;
        if i < 115 {
            let (path, body) = register(team);
            f.request(&path, "admin", Some(&body), 200).await;
        }
        if i < 106 || (115..117).contains(&i) {
            f.action("admin", &mark(i64::from(i < 115), i >= 115, false), 200)
                .await;
        }
    }
    f.team = teams[0];
    f.action("admin", &mark(2, false, true), 200).await;
    f.action(
        "admin",
        &decision("disqualification.apply", 3, "Review"),
        200,
    )
    .await;
    let stats = f.dashboard().await;
    for (key, count) in [
        ("total_teams", 120),
        ("registered_teams", 115),
        ("unregistered_teams", 5),
        ("admitted_teams", 108),
        ("registered_not_admitted", 9),
        ("admitted_not_registered", 2),
        ("disqualified_teams", 1),
        ("teams_with_violation", 0),
    ] {
        assert_eq!(stats[key], count, "{key}");
    }
    let list = f.teams().await;
    assert_eq!(list["teams"].as_array().unwrap().len(), 120);
    for (i, team) in list["teams"].as_array().unwrap().iter().enumerate() {
        assert_eq!(team["id"], teams[i].to_string());
        assert_eq!(team["registration_id"].is_string(), i < 115);
        let flags = &list["team_states"][team["id"].as_str().unwrap()];
        assert_eq!(flags["admitted"], i < 106 || (115..117).contains(&i));
        assert_eq!(flags["disqualified"], i == 0);
    }
    f.team = teams[1];
    f.action("admin", &decision("admission.cancel", 2, "Wrong team"), 200)
        .await;
    let stats = f.dashboard().await;
    assert_eq!(stats["admitted_teams"], 107);
    assert_eq!(stats["registered_not_admitted"], 10);
    f.action("admin", &mark(3, false, false), 200).await;
    let (path, body) = register(teams[115]);
    f.request(&path, "admin", Some(&body), 200).await;
    let stats = f.dashboard().await;
    assert_eq!(stats["registered_teams"], 116);
    assert_eq!(stats["unregistered_teams"], 4);
    assert_eq!(stats["admitted_teams"], 108);
    assert_eq!(stats["admitted_not_registered"], 1);
    assert_eq!(stats["registered_not_admitted"], 9);
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 17"]
async fn offline_followup_revalidates_identity_rights_and_confirmations_once() {
    let f = Fixture::new().await;
    f.enable().await;
    let mut future = mark(1, true, false);
    let invalid = f.action("1", &future, 409).await;
    f.action(
        "admin",
        &decision("disqualification.apply", 0, "Suspended"),
        200,
    )
    .await;
    let mut known = mark(1, true, false);
    let known_denial = f.action("1", &known, 422).await;
    known["offline_passage"] = json!(true);
    assert_eq!(f.action("1", &known, 422).await, known_denial);
    let online = mark(0, true, false);
    let rejected = f.action("1", &online, 422).await;
    let mut offline = online.clone();
    offline["offline_passage"] = json!(true);
    let mut altered = offline.clone();
    altered["occurred_at_ms"] = json!(10);
    assert_eq!(
        f.action("1", &altered, 409).await["reason"],
        "operation_id_reused"
    );
    f.privileges("2222", &["hall_admission"]).await;
    assert_eq!(
        f.action("2", &offline, 409).await["reason"],
        "operation_id_reused"
    );
    f.privileges("1111", &["registration"]).await;
    let denied = f.action("1", &offline, 403).await;
    assert_eq!(denied["reason"], "hall_admission_permission_required");
    f.privileges("1111", &["registration", "hall_admission"])
        .await;
    assert_eq!(f.action("1", &offline, 403).await, denied);
    assert_eq!(f.action("1", &online, 422).await, rejected);
    let mut missing = mark(0, false, false);
    assert_eq!(
        f.action("1", &missing, 422).await["reason"],
        "team_disqualified"
    );
    missing["offline_passage"] = json!(true);
    let unconfirmed = f.action("1", &missing, 422).await;
    assert_eq!(unconfirmed["reason"], "confirm_unregistered_required");
    f.action(
        "admin",
        &decision("disqualification.lift", 1, "Appeal"),
        200,
    )
    .await;
    f.request(
        &format!("{}/registrations", f.root()),
        "1",
        Some(&f.registration()),
        200,
    )
    .await;
    assert_eq!(f.action("1", &missing, 422).await, unconfirmed);
    assert_eq!(f.action("1", &known, 422).await, known_denial);
    f.action("1", &mark(3, false, false), 200).await;
    f.action("admin", &decision("admission.cancel", 4, "Mistake"), 200)
        .await;
    future["offline_passage"] = json!(true);
    assert_eq!(f.action("1", &future, 409).await, invalid);
    assert_eq!(f.state().await["last_sequence"], 5);
    f.assert_incident(false).await;
}
