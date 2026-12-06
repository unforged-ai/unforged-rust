//! Every Loupe call, and the examples that use them, against a stand-in API (UNF-1143).
use std::time::Duration;

use serde_json::{json, Value};
use unforged::loupe::{
    CaseFilters, Declared, Introducer, KeepInFolio, LoupeOptions, NewCase, Outcome,
};
use unforged::{Error, Mode, Unforged};
use wiremock::matchers::{body_partial_json, header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

#[allow(dead_code)]
#[path = "../examples/both/cases.rs"]
mod cases_example;
#[allow(dead_code)]
#[path = "../examples/online/money_story.rs"]
mod money_story_example;
#[allow(dead_code)]
#[path = "../examples/online/upload_link.rs"]
mod upload_link_example;

fn online(server: &MockServer) -> Unforged {
    Unforged::builder()
        .mode(Mode::Hosted)
        .api_key("unf_test_key")
        .base_url(server.uri())
        .poll_interval(Duration::from_millis(5))
        .build()
        .unwrap()
}

fn offline(server: &MockServer) -> Unforged {
    Unforged::builder()
        .mode(Mode::Offline)
        .local_url(server.uri())
        .build()
        .unwrap()
}

fn case(status: &str, rounds: u32, outcome: Option<&str>) -> Value {
    json!({
        "id": "cas_1", "object": "loupe.case",
        "applicant": {"name": "Sam Lee", "email": null, "reference": "APP-1042"},
        "introducer": null, "fraud_type": "mortgages", "status": status,
        "nothing_back": false, "chase_on": null, "created_by": "Ana",
        "rounds": (1..=rounds).map(|r| json!({"round": r, "check_id": format!("lck_{r}"), "status": "completed",
            "created_at": "x", "channel": "api", "replaced": if r == 1 { json!([0]) } else { json!([]) },
            "replaces": if r == 2 { json!([{"index": 0, "replaces_round": 1, "replaces_index": 0,
                "comparison": {"same": ["holder"], "differ": ["closing_balance"], "unread": []}}]) } else { json!([]) }
        })).collect::<Vec<_>>(),
        "requests": [],
        "review": outcome.map(|o| json!({"outcome": o, "note": "n", "round": 2, "by": "Ana", "at": "y"})),
        "matter_id": null, "created_at": "2026-12-01T00:00:00Z", "new_field": true
    })
}

fn round_check(n: u32) -> Value {
    json!({"id": format!("lck_{n}"), "status": "queued", "created_at": "x", "documents": [],
           "case": {"case_id": "cas_1", "round": n}})
}

async fn mount_case_flow(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/loupe/cases"))
        .and(header_exists("idempotency-key"))
        .and(body_partial_json(
            json!({"applicant": {"name": "Sam Lee", "reference": "APP-1042"}}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(case("to_decide", 0, None)))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/loupe/cases/cas_1/rounds"))
        .respond_with(|req: &Request| {
            let body = String::from_utf8_lossy(&req.body);
            let n = if body.contains("name=\"replaces\"") {
                2
            } else {
                1
            };
            ResponseTemplate::new(202).set_body_json(round_check(n))
        })
        .expect(2)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/loupe/cases/cas_1/review"))
        .and(body_partial_json(json!({"outcome": "genuine"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(case("decided", 2, Some("genuine"))))
        .expect(1)
        .mount(server)
        .await;
}

fn sample_files() -> (tempfile::TempDir, [String; 3]) {
    let dir = tempfile::tempdir().unwrap();
    let names = ["statement.pdf", "payslip.pdf", "new-statement.pdf"].map(|n| {
        let p = dir.path().join(n);
        std::fs::write(&p, b"%PDF-1.7 sample").unwrap();
        p.to_string_lossy().into_owned()
    });
    (dir, names)
}

async fn replaces_sent(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("/rounds"))
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect()
}

#[tokio::test]
async fn the_cases_example_runs_online() {
    let server = MockServer::start().await;
    mount_case_flow(&server).await;
    let (_dir, [a, b, c]) = sample_files();
    let decided = cases_example::run(&online(&server), &a, &b, &c)
        .await
        .unwrap();
    assert_eq!(decided.status, "decided");
    assert_eq!(decided.review.as_ref().unwrap().outcome, "genuine");
    let latest = decided.latest_round().unwrap();
    assert_eq!(latest.round, 2);
    assert_eq!(
        latest.replaces[0].comparison.as_ref().unwrap().differ,
        ["closing_balance"]
    );
    assert_eq!(decided.rounds[0].replaced, [0]);
    assert_eq!(decided.review.as_ref().unwrap().round, 2);
    assert_eq!(decided.extra["new_field"], true);
    let rounds = replaces_sent(&server).await;
    assert!(
        rounds[1].contains(r#"[{"index":0,"round":1}]"#),
        "{}",
        rounds[1]
    );
    let sent = &server.received_requests().await.unwrap()[0];
    assert_eq!(sent.headers["authorization"], "Bearer unf_test_key");
}

#[tokio::test]
async fn the_same_cases_example_runs_offline_through_the_local_api() {
    let server = MockServer::start().await;
    mount_case_flow(&server).await;
    let (_dir, [a, b, c]) = sample_files();
    let client = offline(&server);
    assert_eq!(client.mode(), Mode::Offline);
    let decided = cases_example::run(&client, &a, &b, &c).await.unwrap();
    assert_eq!(decided.status, "decided");
    // no key was given, so none is sent to the local API
    let sent = &server.received_requests().await.unwrap()[0];
    assert!(!sent.headers.contains_key("authorization"));
}

#[tokio::test]
async fn cases_list_pages_with_a_cursor_ask_for_more_and_suggest() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/loupe/cases"))
        .and(query_param("status", "waiting"))
        .and(query_param("cursor", "cas_0"))
        .and(query_param("matter_id", "mat_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "cases": [case("waiting", 1, None)], "next_cursor": null
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/loupe/cases/cas_1/requests"))
        .and(body_partial_json(
            json!({"asks": ["A newer statement"], "days": 5, "send": false}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": "lrq_1", "url": "https://unforged.sh/u/abc", "asks": ["A newer statement"],
            "note": "", "sent": false, "created_at": "x", "chase_on": "2026-12-06", "answered": false
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/loupe/cases/cas_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(case("waiting", 1, None)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/loupe/cases/cas_1/suggestions"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"suggestions": [
            {"ask": "Your October statement", "why": "October's balance doesn't follow on"}]})),
        )
        .mount(&server)
        .await;

    let client = online(&server);
    let cases = client.loupe().cases();
    let page = cases
        .list(&CaseFilters {
            status: Some("waiting".into()),
            matter_id: Some("mat_1".into()),
            cursor: Some("cas_0".into()),
            limit: None,
        })
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.next_cursor, None);
    let link = cases
        .ask_for_more("cas_1", &["A newer statement"], None, Some(5), false)
        .await
        .unwrap();
    assert_eq!(link.url.as_deref(), Some("https://unforged.sh/u/abc"));
    assert_eq!(link.chase_on.as_deref(), Some("2026-12-06"));
    assert_eq!(cases.get("cas_1").await.unwrap().status, "waiting");
    let ideas = cases.suggestions("cas_1").await.unwrap();
    assert_eq!(ideas[0].ask, "Your October statement");
    // a note left out isn't sent as null
    let asked = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&asked[1].body).unwrap();
    assert!(body.get("note").is_none());
}

#[tokio::test]
async fn cases_say_what_is_wrong_before_sending() {
    let server = MockServer::start().await;
    let client = online(&server);
    let cases = client.loupe().cases();
    assert!(matches!(
        cases.open(NewCase::new(" ", "mortgages")).await,
        Err(Error::InvalidInput(_))
    ));
    let (_dir, [a, b, _]) = sample_files();
    let err = cases
        .add_round("cas_1", [a, b], &[None], LoupeOptions::default())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("one per document"), "{err}");
    assert!(matches!(
        cases.ask_for_more("cas_1", &[], None, None, true).await,
        Err(Error::InvalidInput(_))
    ));
    assert!(matches!(
        cases.get("../keys").await,
        Err(Error::InvalidInput(_))
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn checks_carry_the_applicant_introducer_and_declared_figures() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/loupe/checks"))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({
            "id": "chk_1", "status": "queued", "created_at": "x", "documents": [],
            "applicant": {"reference": "APP-1", "notes": []},
            "introducer": {"id": "br_7", "name": "Best Brokers"}
        })))
        .mount(&server)
        .await;
    let (_dir, [a, _, _]) = sample_files();
    let c = online(&server)
        .loupe()
        .checks()
        .unwrap()
        .create(
            vec![a.into()],
            &LoupeOptions::default()
                .applicant("APP-1")
                .introducer(Introducer::new("br_7").named("Best Brokers"))
                .declared(Declared {
                    yearly_income: Some(42_000),
                    ..Declared::default()
                }),
        )
        .await
        .unwrap();
    assert_eq!(c.applicant.as_deref(), Some("APP-1"));
    assert_eq!(c.introducer.unwrap().name.as_deref(), Some("Best Brokers"));
    let body =
        String::from_utf8_lossy(&server.received_requests().await.unwrap()[0].body).into_owned();
    assert!(
        body.contains("name=\"applicant\"\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nAPP-1")
            || body.contains("APP-1")
    );
    assert!(
        body.contains(r#"{"id":"br_7","name":"Best Brokers"}"#),
        "{body}"
    );
    assert!(body.contains(r#"{"yearly_income":42000}"#), "{body}");
}

#[tokio::test]
async fn the_money_story_example_reads_the_monthly_table_and_summary() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/loupe/checks/chk_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "chk_1", "status": "completed", "created_at": "x", "documents": [],
            "result": {"verdict": "APPROVE", "probability": 0.05, "documents": [],
                "money_story": [{"applicant": "Sam Lee", "headline": "Pay matches what's paid in.",
                    "income": {"covers_months": 2, "months": [
                        {"month": "2026-09", "payslip": {"label": "Net", "pence": 250000},
                         "paid_in": {"label": "In", "pence": 250000}},
                        {"month": "2026-10", "payslip": {"label": "Net", "pence": 251000}}]}}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/loupe/checks/chk_1/summary"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"summary": {
            "wrong": "Nothing stands out.", "fine": "Pay and statements agree.",
            "questions": ["Is the October payment late?"], "model": "m", "written_at": "x"}})))
        .mount(&server)
        .await;
    let rows = money_story_example::run(&online(&server), "chk_1")
        .await
        .unwrap();
    assert_eq!(rows, 2);
}

#[tokio::test]
async fn summaries_switched_off_read_as_none() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/loupe/checks/chk_1/summary"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"summary": null})))
        .mount(&server)
        .await;
    assert_eq!(
        online(&server).loupe().summary("chk_1").await.unwrap(),
        None
    );
}

#[tokio::test]
async fn the_upload_link_example_runs_online_and_says_why_not_offline() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/loupe/requests"))
        .and(body_partial_json(json!({"applicant_name": "Sam Lee", "days": 7})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": "lrq_1", "url": "https://unforged.sh/u/xyz", "asks": [], "created_at": "x", "files": 0
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/loupe/requests"))
        .and(query_param("limit", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"requests": [
            {"id": "lrq_1", "created_by": "Ana", "applicant_name": "Sam Lee", "asks": [], "note": null,
             "created_at": "x", "expires_at": "y", "sent_at": null, "check_id": null, "files": 2}]})))
        .mount(&server)
        .await;
    let client = online(&server);
    let link = upload_link_example::run(&client, "Sam Lee", "sam@example.com")
        .await
        .unwrap();
    assert_eq!(link.url.as_deref(), Some("https://unforged.sh/u/xyz"));
    let listed = client
        .loupe()
        .requests()
        .unwrap()
        .list(Some(5))
        .await
        .unwrap();
    assert_eq!(listed[0].files, 2);

    let off = offline(&server);
    let err = upload_link_example::run(&off, "Sam Lee", "sam@example.com")
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::NotSupported(ref m) if m.contains("online only")),
        "{err}"
    );
    assert!(matches!(
        off.loupe().introducers(None).await,
        Err(Error::NotSupported(_))
    ));
    assert!(matches!(
        off.loupe().overview(None).await,
        Err(Error::NotSupported(_))
    ));
    assert!(matches!(off.loupe().account(), Err(Error::NotSupported(_))));
}

#[tokio::test]
async fn introducers_and_the_overview_are_typed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/loupe/introducers"))
        .and(query_param("days", "90"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "days": 90, "alert_share": 0.25,
            "organisation": {"checks": 400, "flagged": 20, "flagged_share": 0.05, "forged": 3,
                "template_families": 1, "few": false},
            "introducers": [{"id": "br_7", "name": "Best Brokers", "checks": 40, "flagged": 12,
                "flagged_share": 0.3, "forged": 2, "template_families": 1, "few": false}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/loupe/overview"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "days": 30, "bucket": "day", "totals": {"checks": 10},
            "over_time": [], "by_kind": [{"key": "payslip", "checks": 4, "flagged": 1, "flagged_share": 0.25}],
            "by_issuer": [], "by_channel": [], "by_introducer": [],
            "findings": [{"code": "font_mismatch", "checks": 3, "decided": 3, "overruled": 1, "overruled_share": 0.33}]
        })))
        .mount(&server)
        .await;
    let loupe = online(&server);
    let i = loupe.loupe().introducers(Some(90)).await.unwrap();
    assert_eq!(i.introducers[0].flagged, 12);
    assert_eq!(i.alert_share, Some(0.25));
    let o = loupe.loupe().overview(None).await.unwrap();
    assert_eq!(o.by_kind[0].key, "payslip");
    assert_eq!(o.findings[0].overruled, 1);
}

#[tokio::test]
async fn account_calls_reach_their_endpoints() {
    let server = MockServer::start().await;
    let ok = |v: Value| ResponseTemplate::new(200).set_body_json(v);
    for (m, p, v) in [
        ("GET", "/loupe/settings", json!({"folio_keep": "never"})),
        ("PUT", "/loupe/settings", json!({"folio_keep": "decided"})),
        (
            "GET",
            "/loupe/document-policy",
            json!({"rules": [], "updated_by": null, "updated_at": null}),
        ),
        (
            "PUT",
            "/loupe/document-policy",
            json!({"rules": [{"rule": "required", "kind": "payslip"}]}),
        ),
        (
            "GET",
            "/loupe/policies",
            json!({"policies": [{"policy": {"name": "strict"}, "created_by": "Ana", "created_at": "x"}]}),
        ),
        (
            "GET",
            "/loupe/policies/strict",
            json!({"policy": {"name": "strict", "version": 2}, "created_by": "Ana", "created_at": "x"}),
        ),
        (
            "POST",
            "/loupe/policies",
            json!({"policy": {"name": "strict"}, "created_by": "Ana", "created_at": "x"}),
        ),
        (
            "POST",
            "/loupe/rules/try",
            json!({"checks": 50, "changed": 3, "now": {}, "then": {}, "examples": []}),
        ),
        (
            "POST",
            "/loupe/checks/chk_1/folio",
            json!({"id": "chk_1", "status": "completed", "created_at": "x", "documents": []}),
        ),
        (
            "POST",
            "/loupe/audit-files",
            json!({"id": "aud_1", "record_id": "rec_1", "folder": "audit", "checks": ["chk_1"], "receipt": {}}),
        ),
        (
            "POST",
            "/loupe/checks/chk_1/embed",
            json!({"url": "https://unforged.sh/e/1", "expires_at": "x", "origin": "https://crm.example.com", "can_decide": true}),
        ),
    ] {
        Mock::given(method(m))
            .and(path(p))
            .respond_with(ok(v))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/loupe/checks/chk_1/documents/0"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/loupe/checks/chk_1/documents/0/pages/1"))
        .and(header("accept", "image/png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/loupe/overview.csv"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"day,checks\n".to_vec()))
        .mount(&server)
        .await;

    let client = online(&server);
    let a = client.loupe().account().unwrap();
    assert_eq!(a.settings().await.unwrap()["folio_keep"], "never");
    assert_eq!(
        a.save_settings(json!({"folio_keep": "decided"}))
            .await
            .unwrap()["folio_keep"],
        "decided"
    );
    a.document_policy().await.unwrap();
    a.save_document_policy(json!([{"rule": "required", "kind": "payslip"}]))
        .await
        .unwrap();
    assert_eq!(a.policies().await.unwrap()[0].created_by, "Ana");
    assert_eq!(a.policy("strict", None).await.unwrap().policy["version"], 2);
    a.save_policy(json!({"name": "strict"})).await.unwrap();
    assert_eq!(a.try_rules(json!([])).await.unwrap().changed, 3);
    a.keep_in_folio(
        "chk_1",
        KeepInFolio {
            folder: "loans".into(),
            ..KeepInFolio::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        a.audit_file(&["chk_1"], "audit").await.unwrap().record_id,
        "rec_1"
    );
    assert!(
        a.embed("chk_1", "https://crm.example.com", Some(30), true)
            .await
            .unwrap()
            .can_decide
    );
    assert_eq!(a.document("chk_1", 0).await.unwrap(), b"%PDF");
    assert_eq!(a.page("chk_1", 0, 1).await.unwrap(), b"\x89PNG");
    assert_eq!(a.overview_csv(Some(30)).await.unwrap(), b"day,checks\n");
}

#[tokio::test]
async fn review_works_the_same_online_and_offline() {
    for local in [false, true] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/loupe/checks/chk_1/review"))
            .and(body_partial_json(
                json!({"outcome": "fraud", "note": "Edited balance"}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "chk_1", "status": "completed", "created_at": "x", "documents": [],
                "review": {"outcome": "fraud", "note": "Edited balance", "by": "Ana", "at": "y"}
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = if local {
            offline(&server)
        } else {
            online(&server)
        };
        let c = client
            .loupe()
            .review("chk_1", Outcome::Fraud, "Edited balance")
            .await
            .unwrap();
        assert_eq!(c.review.unwrap().outcome, "fraud");
    }
}

#[tokio::test]
async fn rate_limited_case_calls_retry_with_the_same_idempotency_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/loupe/cases"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0")
                .set_body_json(json!({"code": "rate_limited", "detail": "slow down"})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/loupe/cases"))
        .respond_with(ResponseTemplate::new(201).set_body_json(case("to_decide", 0, None)))
        .mount(&server)
        .await;
    online(&server)
        .loupe()
        .cases()
        .open(NewCase::new("Sam Lee", "mortgages").reference("APP-1042"))
        .await
        .unwrap();
    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0].headers["idempotency-key"],
        sent[1].headers["idempotency-key"]
    );
}
