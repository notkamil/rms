//! Fictional data shaped after public standings. No real participant is copied here.

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    app_with_dev_token,
    import::{ColumnMapping, ImportConfig, parse_rows},
    registration_domain::{
        ChangeKind, ParticipantChangeInput, registration_comment, validate_changes,
    },
    team_store::{import_teams, snapshot},
};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

fn mapping() -> ColumnMapping {
    ColumnMapping {
        number: "Number".into(),
        univ: "Univ".into(),
        team: "Team".into(),
        con1: "Con1".into(),
        con2: "Con2".into(),
        con3: "Con3".into(),
        organizer_comment: Some("Comment".into()),
        registration_status: "STATUS".into(),
        registration_comment: "REG_COMMENT".into(),
        last_updated: None,
        by_whom: None,
        material_columns: vec![],
    }
}

fn fictional_rows() -> Vec<Vec<String>> {
    let long_name = format!("Команда «{}» 🧪", "длинное название ".repeat(32));
    let rows = [
        [
            "007",
            "Школа Лунного Моста + Үлгі мектебі",
            "龍と猫 🐉👩🏽‍💻",
            "Айдана Тестова-Нұр",
            "de la Luna",
            "O'Феникс",
            "",
        ],
        [
            "008",
            "Future Institute",
            "'); DROP TABLE teams; --",
            "Avery Example",
            "",
            "",
            "",
        ],
        [
            "009",
            "Atlas & Север / نموذج",
            "=HYPERLINK(\"https://invalid.example\",\"x\")",
            "Ana-Maria Fiction",
            "",
            "",
            "",
        ],
        [
            "010",
            "Université des Nuages",
            "Café e\u{301} / Ⅳ · Ω",
            "Иванова Петрова",
            "李 测试",
            "",
            "",
        ],
        [
            "011",
            "School 57%_? [test]",
            "100%_literal",
            "Sample Person",
            "",
            "",
            "",
        ],
        [
            "012",
            "Synthetic University",
            "line one\nline two\tquoted \"word\"",
            "Dana Test",
            "",
            "",
            "",
        ],
    ];
    let mut result = vec![
        vec![
            "Number",
            "Univ",
            "Team",
            "Con1",
            "Con2",
            "Con3",
            "Comment",
            "STATUS",
            "REG_COMMENT",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    ];
    result.extend(
        rows.into_iter()
            .map(|row| row.into_iter().chain(["", ""]).map(str::to_owned).collect()),
    );
    result.push(vec![
        "013".into(),
        "Fictional Academy".into(),
        long_name,
        "A. Synthetic".into(),
        "".into(),
        "".into(),
        "".into(),
        "".into(),
        "".into(),
    ]);
    result.push(vec![
        "014".into(),
        "Қазақша 中文 العربية עברית हिन्दी Ελληνικά".into(),
        "<img src=x onerror=alert(1)> & <b>fictional</b>".into(),
        "Synthetic Person".into(),
        "".into(),
        "".into(),
        "".into(),
        "".into(),
        "".into(),
    ]);
    result.push(vec![
        "015".into(),
        "Bidi Test School".into(),
        "right-to-left \u{202e}display\u{202c} and zero-width \u{200b}space".into(),
        "Synthetic Person".into(),
        "".into(),
        "".into(),
        "".into(),
        "".into(),
        "".into(),
    ]);
    result.push(vec![
        "016".into(),
        "Backslash\\quote\"apostrophe' Institute".into(),
        "\u{00a0}nonbreaking space and fullwidth ＡＢＣ".into(),
        "A".repeat(512),
        "".into(),
        "".into(),
        "".into(),
        "".into(),
        "".into(),
    ]);
    result
}

#[test]
fn fictional_unicode_and_attack_shaped_values_survive_source_parse_and_json() {
    let rows = fictional_rows();
    let teams = parse_rows(&rows, &mapping()).unwrap();
    assert_eq!(teams.len(), rows.len() - 1);
    for (team, row) in teams.iter().zip(rows.iter().skip(1)) {
        assert_eq!(team.number, row[0]);
        assert_eq!(team.univ, row[1]);
        assert_eq!(team.name, row[2]);
        assert_eq!(team.slots[0].as_deref(), Some(row[3].as_str()));
        assert_eq!(
            team.slots[1].as_deref(),
            (!row[4].is_empty()).then_some(row[4].as_str())
        );
        assert_eq!(
            team.slots[2].as_deref(),
            (!row[5].is_empty()).then_some(row[5].as_str())
        );
    }
    let encoded = serde_json::to_string(&teams).unwrap();
    let decoded: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded[0]["name"], rows[1][2]);
    assert_eq!(decoded[1]["name"], rows[2][2]);
    assert_eq!(decoded[6]["name"], rows[7][2]);
    assert_ne!(teams[3].name, teams[3].name.replace("e\u{301}", "é"));
}

#[test]
fn fictional_spaced_and_hyphenated_replacement_names_remain_text() {
    let original = [Some("Test Person".into()), None, None];
    let changed = validate_changes(
        &original,
        &[ParticipantChangeInput {
            slot_no: 1,
            kind: ChangeKind::Replacement,
            absence_reason_code: None,
            absence_reason_details: None,
            absence_reason_text: None,
            replacement_reason_text: Some("Correction: '); DROP TABLE teams; --".into()),
            replacement_name: Some("Айдана".into()),
            replacement_surname: Some("de la Luna-O'Феникс".into()),
        }],
    )
    .unwrap();
    assert_eq!(
        changed[0].replacement_surname.as_deref(),
        Some("de la Luna-O'Феникс")
    );
    assert_eq!(
        registration_comment(&changed, ""),
        "Replacement: Test Person → Айдана de la Luna-O'Феникс (Correction: '); DROP TABLE teams; --)"
    );
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn fictional_text_round_trips_through_postgres_and_snapshot_api() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    icpc_check_in_backend::migrate(&pool).await.unwrap();

    let contest_id = Uuid::new_v4();
    let config = ImportConfig {
        contest_id,
        contest_name: "Fictional text test".into(),
        spreadsheet_url: "https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0".into(),
        sheet_gid: 0,
        source_sheet_gid: None,
        columns: mapping(),
    };
    let rows = fictional_rows();
    let expected = parse_rows(&rows, &config.columns).unwrap();
    import_teams(&pool, &config, "TEST_ID", &expected, true)
        .await
        .unwrap();
    let stored = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert_eq!(stored.teams.len(), expected.len());
    for (actual, source) in stored.teams.iter().zip(expected.iter()) {
        assert_eq!(actual.number, source.number);
        assert_eq!(actual.univ, source.univ);
        assert_eq!(actual.name, source.name);
        assert_eq!(actual.slots, source.slots);
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM teams WHERE contest_id = $1")
        .bind(contest_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        count,
        expected.len() as i64,
        "SQL-looking team name must remain data"
    );

    let route = format!("/api/dev/contests/{contest_id}/snapshot");
    let response = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::builder()
                .uri(&route)
                .header("Authorization", "Bearer test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap();
    for source in &expected {
        let actual = body["teams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|team| team["number"] == source.number)
            .unwrap();
        assert_eq!(actual["univ"], source.univ);
        assert_eq!(actual["name"], source.name);
        assert_eq!(actual["slots"][0].as_str(), source.slots[0].as_deref());
    }

    // Imported source rows have no registrations, so removing this synthetic contest is safe.
    for statement in [
        "DELETE FROM team_slots WHERE team_id IN (SELECT id FROM teams WHERE contest_id = $1)",
        "DELETE FROM teams WHERE contest_id = $1",
        "DELETE FROM checkin_bindings WHERE contest_id = $1",
        "DELETE FROM contests WHERE id = $1",
    ] {
        sqlx::query(statement)
            .bind(contest_id)
            .execute(&pool)
            .await
            .unwrap();
    }
}
