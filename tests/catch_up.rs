//! The calls added for API 2026-12-01 (UNF-1337), against a stand-in API.
use std::time::Duration;

use serde_json::{json, Value};
use unforged::folio::{ExportOptions, FilingOptions, Why};
use unforged::loupe::{Declared, DepositSource, LoupeOptions, NewGiver, NewRequest};
use unforged::{Mode, Unforged};
use wiremock::matchers::{body_json, body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn online(server: &MockServer) -> Unforged {
    Unforged::builder()
        .mode(Mode::Hosted)
        .api_key("unf_test_key")
        .base_url(server.uri())
        .poll_interval(Duration::from_millis(5))
        .build()
        .unwrap()
}

async fn answer(server: &MockServer, verb: &str, at: &str, status: u16, body: Value) {
    Mock::given(method(verb))
        .and(path(at))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn declared_carries_everything_the_applicant_told_you_in_pence() {
    let d = Declared {
        yearly_income: Some(4_200_000),
        applicant_type: Some("salaried".into()),
        first_time_buyer: Some(true),
        deposit: Some(3_500_000),
        deposit_sources: vec![
            DepositSource::new("savings", 1_500_000),
            DepositSource::gift(2_000_000, "Margaret Smith"),
        ],
        joint: Some(Box::new(Declared {
            name: Some("Alex Smith".into()),
            ..Declared::default()
        })),
        ..Declared::default()
    };
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/loupe/requests"))
        .and(body_partial_json(json!({"declared": {
            "yearly_income": 4_200_000, "applicant_type": "salaried", "first_time_buyer": true,
            "deposit_sources": [{"kind": "savings", "amount": 1_500_000},
                                {"kind": "gift", "amount": 2_000_000, "giver": "Margaret Smith"}],
            "joint": {"name": "Alex Smith"}
        }})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "lrq_1", "url": "u"})))
        .mount(&server)
        .await;
    let c = online(&server);
    c.loupe()
        .requests()
        .unwrap()
        .create(NewRequest::to("Jane Smith").declared(d.clone()))
        .await
        .unwrap();
    let _ = LoupeOptions::default().declared(d);
}

#[tokio::test]
async fn loupe_asks_givers_answers_sums_and_hands_over_personal_data() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/loupe/checks/lck_1/givers"))
        .and(body_json(
            json!({"giver_name": "Margaret Smith", "giver_email": "m@example.com", "days": 5}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"url": "g"})))
        .mount(&server)
        .await;
    answer(
        &server,
        "POST",
        "/loupe/requests/lrq_1/givers",
        201,
        json!({"url": "r"}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/loupe/checks/lck_1/ask"))
        .and(body_json(json!({"question": "What came in during March?"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"answer": "£3,100"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/loupe/checks/lck_1/personal-data"))
        .and(query_param("for", "giver"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"PK".to_vec()))
        .mount(&server)
        .await;
    let c = online(&server);
    let account = c.loupe().account().unwrap();
    let g = NewGiver::named("Margaret Smith")
        .email("m@example.com")
        .days(5);
    assert_eq!(account.ask_giver("lck_1", g).await.unwrap()["url"], "g");
    let r = c.loupe().requests().unwrap();
    assert_eq!(
        r.ask_giver("lrq_1", NewGiver::named("M")).await.unwrap()["url"],
        "r"
    );
    assert!(r.ask_giver("lrq_1", NewGiver::named(" ")).await.is_err());
    assert_eq!(
        account
            .ask("lck_1", "What came in during March?")
            .await
            .unwrap(),
        "£3,100"
    );
    assert_eq!(
        account.personal_data("lck_1", Some("giver")).await.unwrap(),
        b"PK"
    );
}

#[tokio::test]
async fn the_fraud_network_calls_reach_their_routes() {
    let server = MockServer::start().await;
    answer(
        &server,
        "GET",
        "/loupe/network/settings",
        200,
        json!({"mode": "known"}),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path("/loupe/network/settings"))
        .and(body_partial_json(json!({"mode": "anonymous"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"mode": "anonymous"})))
        .mount(&server)
        .await;
    answer(
        &server,
        "GET",
        "/loupe/network/matches",
        200,
        json!({"matches": [{"check_id": "lck_1"}]}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/loupe/checks/lck_1/network/challenge"))
        .and(body_json(json!({"mark": "m1", "reason": "genuine", "detail": "bank copy", "decide_genuine": true})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": "chl_1"})))
        .mount(&server)
        .await;
    answer(
        &server,
        "POST",
        "/loupe/network/challenges/chl_1/answer",
        200,
        json!({"id": "lck_2", "status": "completed"}),
    )
    .await;
    answer(
        &server,
        "GET",
        "/loupe/network/conversations",
        200,
        json!({"conversations": []}),
    )
    .await;
    answer(
        &server,
        "POST",
        "/loupe/network/conversations",
        201,
        json!({"id": "cnv_1"}),
    )
    .await;
    answer(
        &server,
        "GET",
        "/loupe/network/conversations/cnv_1",
        200,
        json!({"id": "cnv_1"}),
    )
    .await;
    answer(
        &server,
        "POST",
        "/loupe/network/conversations/cnv_1/messages",
        200,
        json!({"id": "cnv_1"}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/loupe/network/conversations/cnv_1/action"))
        .and(body_json(json!({"action": "close"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"state": "closed"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/loupe/network/conversations/cnv_1/messages/2/pages/1",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"png".to_vec()))
        .mount(&server)
        .await;
    answer(
        &server,
        "GET",
        "/loupe/network/alerts",
        200,
        json!({"alerts": [{"id": "nal_1"}]}),
    )
    .await;
    answer(
        &server,
        "POST",
        "/loupe/network/alerts/nal_1/reply",
        201,
        json!({"sent": true}),
    )
    .await;

    let c = online(&server);
    let n = c.loupe().network().unwrap();
    assert_eq!(n.settings().await.unwrap()["mode"], "known");
    assert_eq!(
        n.set_mode("anonymous", None, None).await.unwrap()["mode"],
        "anonymous"
    );
    assert_eq!(n.matches(false, Some(10)).await.unwrap().len(), 1);
    assert_eq!(
        n.challenge("lck_1", "m1", "genuine", "bank copy", true)
            .await
            .unwrap()["id"],
        "chl_1"
    );
    assert_eq!(
        n.answer_challenge("chl_1", "lck_2", "genuine", "ok")
            .await
            .unwrap()
            .id,
        "lck_2"
    );
    n.conversations().await.unwrap();
    n.start_conversation("lck_1", "m1", "Other Bank", "hello")
        .await
        .unwrap();
    n.conversation("cnv_1").await.unwrap();
    n.write("cnv_1", "thanks").await.unwrap();
    n.share("cnv_1", "fraud", "same template", Some(("lck_1", 0)))
        .await
        .unwrap();
    assert_eq!(
        n.act("cnv_1", "close", None).await.unwrap()["state"],
        "closed"
    );
    assert_eq!(n.shared_page("cnv_1", 2, 1).await.unwrap(), b"png");
    assert_eq!(n.alerts().await.unwrap().len(), 1);
    assert_eq!(
        n.reply_to_alert("nal_1", "seen it").await.unwrap()["sent"],
        true
    );
    assert!(Unforged::builder()
        .mode(Mode::Offline)
        .build()
        .unwrap()
        .loupe()
        .network()
        .is_err());
}

fn package(status: &str) -> Value {
    json!({"id": "pkg_2", "title": "Loan", "status": status, "documents": [], "signers": []})
}

#[tokio::test]
async fn sig_copies_saves_drafts_counts_and_return_settings() {
    let server = MockServer::start().await;
    answer(
        &server,
        "POST",
        "/sig/packages/pkg_1/copy",
        201,
        package("draft"),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path("/sig/packages/pkg_2/draft"))
        .and(body_json(json!({"title": "Loan", "send": true})))
        .respond_with(ResponseTemplate::new(200).set_body_json(package("sent")))
        .mount(&server)
        .await;
    answer(&server, "GET", "/sig/counts", 200, json!({"drafts": 2})).await;
    answer(
        &server,
        "GET",
        "/sig/settings/return",
        200,
        json!({"default_url": null, "origins": []}),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path("/sig/settings/return"))
        .and(body_json(
            json!({"default_url": "https://example.com/done", "origins": ["https://example.com"]}),
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"default_url": "https://example.com/done"})),
        )
        .mount(&server)
        .await;
    let c = online(&server);
    let sig = c.sig().unwrap();
    assert_eq!(sig.copy_package("pkg_1").await.unwrap().status, "draft");
    let sent = sig
        .save_draft("pkg_2", json!({"title": "Loan", "send": true}))
        .await
        .unwrap();
    assert_eq!(sent.status, "sent");
    assert_eq!(sig.counts().await.unwrap()["drafts"], 2);
    sig.return_settings().await.unwrap();
    sig.set_return_settings(Some("https://example.com/done"), &["https://example.com"])
        .await
        .unwrap();
}

#[tokio::test]
async fn nib_images_and_developer_licences() {
    let server = MockServer::start().await;
    for p in [
        "/nib/checks/job_1/items/0/specimen-pages/1/image",
        "/nib/checks/job_1/items/0/documents/1/signatures/2/image",
    ] {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"png".to_vec()))
            .mount(&server)
            .await;
    }
    answer(
        &server,
        "GET",
        "/licensing/developer",
        200,
        json!({"available": true, "can_take": true}),
    )
    .await;
    answer(&server, "POST", "/licensing/developer", 201, json!({"id": "lic_1", "includes": ["verify"],
        "valid_from": "2026-12-18", "valid_until": "2027-01-17", "status": "active", "token": "a.b.c"})).await;
    answer(
        &server,
        "GET",
        "/licensing/releases/latest/packs/linux-x86_64",
        200,
        json!({"files": []}),
    )
    .await;
    let c = online(&server);
    let checks = c.nib().checks().unwrap();
    assert_eq!(
        checks.specimen_page_image("job_1", 0, 1).await.unwrap(),
        b"png"
    );
    assert_eq!(
        checks
            .document_signature_image("job_1", 0, 1, 2)
            .await
            .unwrap(),
        b"png"
    );
    let l = c.licensing();
    assert_eq!(l.developer().await.unwrap()["can_take"], true);
    assert_eq!(l.take_developer().await.unwrap().token.expose(), "a.b.c");
    l.release_pack("latest", "linux-x86_64").await.unwrap();
}

#[tokio::test]
async fn a_large_file_goes_up_in_signed_parts_and_comes_back_filed() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("archive.pdf");
    std::fs::write(&file, b"abcdefghij").unwrap();
    Mock::given(method("POST"))
        .and(path("/folio/uploads"))
        .and(body_partial_json(
            json!({"name": "archive.pdf", "size": 10, "folder": "loans"}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": "lup_1", "state": "uploading", "size": 10, "part_size": 4, "part_count": 3
        })))
        .mount(&server)
        .await;
    let base = server.uri();
    Mock::given(method("POST"))
        .and(path("/folio/uploads/lup_1/parts"))
        .respond_with(move |r: &Request| {
            let v: Value = serde_json::from_slice(&r.body).unwrap();
            let n = v["parts"][0]["number"].as_u64().unwrap();
            ResponseTemplate::new(200).set_body_json(json!({"parts": [{
                "number": n, "method": "PUT", "url": format!("{base}/storage/{n}"),
                "headers": {"x-amz-checksum-sha256": v["parts"][0]["sha256"]}
            }]}))
        })
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    answer(
        &server,
        "POST",
        "/folio/uploads/lup_1/complete",
        202,
        json!({"id": "lup_1", "state": "checking"}),
    )
    .await;
    answer(
        &server,
        "GET",
        "/folio/uploads/lup_1",
        200,
        json!({"id": "lup_1", "state": "filed", "record_id": "rec_9"}),
    )
    .await;

    let c = online(&server);
    let receipt = c
        .folio()
        .unwrap()
        .uploads()
        .file(&file, FilingOptions::folder("loans"), None)
        .await
        .unwrap();
    assert_eq!(receipt.record_id, "rec_9");
    assert_eq!(
        receipt.sha256,
        "72399361da6a7754fec986dca5b7cbaf1c810a28ded4abaf56b2106d06cb78b0"
    );
    let got = server.received_requests().await.unwrap();
    let puts: Vec<&Request> = got.iter().filter(|r| r.method.as_str() == "PUT").collect();
    assert_eq!(puts.len(), 3);
    assert!(puts
        .iter()
        .all(|r| r.headers.get("authorization").is_none()));
    assert_eq!(puts[2].body, b"ij");
    assert!(puts[0].headers.get("x-amz-checksum-sha256").is_some());
    let complete = got
        .iter()
        .find(|r| r.url.path() == "/folio/uploads/lup_1/complete")
        .unwrap();
    let v: Value = serde_json::from_slice(&complete.body).unwrap();
    assert_eq!(v["parts"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn folio_exports_links_pins_restores_imports_and_folders() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/folio/exports"))
        .and(header("unforged-reason-code", "audit"))
        .and(body_json(
            json!({"kind": "records", "folder": "loans", "recursive": true}),
        ))
        .respond_with(
            ResponseTemplate::new(202)
                .set_body_json(json!({"id": "fex_1", "kind": "records", "state": "queued"})),
        )
        .mount(&server)
        .await;
    answer(
        &server,
        "GET",
        "/folio/exports/fex_1",
        200,
        json!({"id": "fex_1", "state": "ready", "records": 4}),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/folio/exports/fex_1/download"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"PK".to_vec()))
        .mount(&server)
        .await;
    answer(
        &server,
        "POST",
        "/folio/records/rec_1/link",
        201,
        json!({"id": "lnk_1", "record_id": "rec_1", "url": "https://x", "expires_at_ms": 1}),
    )
    .await;
    answer(
        &server,
        "POST",
        "/folio/records/rec_1/restore",
        202,
        json!({"created": true}),
    )
    .await;
    answer(
        &server,
        "GET",
        "/folio/records/rec_1/restore",
        200,
        json!({"storage": "archive"}),
    )
    .await;
    answer(
        &server,
        "GET",
        "/folio/restores",
        200,
        json!({"restores": []}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/folio/pins"))
        .and(body_json(
            json!({"kind": "folder", "value": "loans", "code": "case", "text": null}),
        ))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(json!({"id": "pin_1", "scope_kind": "folder"})),
        )
        .mount(&server)
        .await;
    answer(
        &server,
        "GET",
        "/folio/pins",
        200,
        json!({"pins": [{"id": "pin_1"}]}),
    )
    .await;
    answer(
        &server,
        "POST",
        "/folio/pins/pin_1/end",
        200,
        json!({"id": "pin_1", "ended_at_ms": 2}),
    )
    .await;
    answer(&server, "POST", "/folio/imports", 200, json!({"added": 1})).await;
    answer(
        &server,
        "POST",
        "/folio/imports/imp_1/content",
        202,
        json!({"state": "filed"}),
    )
    .await;
    answer(
        &server,
        "POST",
        "/folio/imports/imp_1/close",
        200,
        json!({"state": "closed"}),
    )
    .await;
    answer(
        &server,
        "GET",
        "/folio/imports/imp_1/report",
        200,
        json!({"failures": []}),
    )
    .await;
    answer(
        &server,
        "GET",
        "/folio/folders/detail",
        200,
        json!({"path": "loans"}),
    )
    .await;
    answer(
        &server,
        "POST",
        "/folio/folders/protect",
        200,
        json!({"folder": "loans", "protected": true}),
    )
    .await;
    answer(
        &server,
        "POST",
        "/folio/folders/rename",
        202,
        json!({"id": "apr_1", "state": "pending", "action": "rename"}),
    )
    .await;
    for (p, v) in [
        ("/folio/usage", json!({"stored": 1})),
        ("/folio/profiles", json!({"profiles": []})),
        ("/folio/residency", json!({"home_region": "uk-london"})),
        (
            "/folio/head-key",
            json!({"region": "uk-london", "key_id": "k1", "public_key": "p"}),
        ),
        ("/folio/grants", json!({"grants": []})),
    ] {
        answer(&server, "GET", p, 200, v).await;
    }

    let c = online(&server);
    let f = c.folio().unwrap();
    let why = || Why::code("case");
    let reason = || Some(unforged::folio::AccessReason::code("audit"));
    let e = f
        .exports()
        .create(
            ExportOptions::kind("records").folder("loans", true),
            reason(),
        )
        .await
        .unwrap();
    assert_eq!(f.exports().wait(&e.id, None).await.unwrap().records, 4);
    assert_eq!(f.exports().download(&e.id).await.unwrap(), b"PK");
    assert_eq!(
        f.records()
            .link("rec_1", Some(300), None)
            .await
            .unwrap()
            .url,
        "https://x"
    );
    f.records()
        .restore("rec_1", Default::default(), None)
        .await
        .unwrap();
    f.records().restore_status("rec_1").await.unwrap();
    f.restores(true, None).await.unwrap();
    assert_eq!(
        f.pins().pin("folder", "loans", why()).await.unwrap().id,
        "pin_1"
    );
    assert_eq!(f.pins().list(false).await.unwrap().len(), 1);
    assert_eq!(
        f.pins().end("pin_1", why()).await.unwrap().ended_at_ms,
        Some(2)
    );
    f.imports()
        .add(
            "old-dms",
            "iManage",
            vec![json!({"reference": "1", "folder": "a", "name": "b.pdf"})],
        )
        .await
        .unwrap();
    f.imports()
        .send("imp_1", "1", b"%PDF".to_vec())
        .await
        .unwrap();
    f.imports().close("imp_1").await.unwrap();
    f.imports().report("imp_1").await.unwrap();
    f.folders().get("loans").await.unwrap();
    f.folders().protect("loans", why()).await.unwrap();
    assert!(matches!(
        f.folders().rename("loans", "lending", why()).await.unwrap(),
        unforged::folio::Change::Pending(_)
    ));
    f.usage().await.unwrap();
    f.profiles().await.unwrap();
    assert_eq!(f.residency().await.unwrap()["home_region"], "uk-london");
    assert_eq!(f.head_key().await.unwrap().key_id, "k1");
    f.grants().await.unwrap();
}
