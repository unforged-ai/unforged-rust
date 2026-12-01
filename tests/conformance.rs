//! The shared conformance suite (UNF-1147): every SDK plays the same scenarios against the
//! stand-in API. Point `UNFORGED_CONFORMANCE_DIR` at the suite's folder (the platform repo's
//! `conformance/`, or the unpacked `conformance-<version>.tar.gz`); without it this test says so
//! and passes, so the rest of the tests still run anywhere.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::{json, Value};
use unforged::loupe::{CaseFilters, LoupeOptions, NewCase, Outcome, Replaces};
use unforged::{webhooks, Error, File, Mode, Unforged};

struct StandIn(Child);

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn start_standin(dir: &Path) -> (StandIn, String) {
    let mut child = Command::new("python3")
        .arg(dir.join("standin.py"))
        .args(["--port", "0"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3 runs the stand-in");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let url = line
        .trim()
        .strip_prefix("listening on ")
        .unwrap_or_else(|| panic!("the stand-in said {line:?}"))
        .to_string();
    (StandIn(child), url)
}

fn s<'a>(args: &'a Value, k: &str) -> &'a str {
    args.get(k).and_then(Value::as_str).unwrap_or("")
}

fn outcome(v: &str) -> Outcome {
    match v {
        "fraud" => Outcome::Fraud,
        "inconclusive" => Outcome::Inconclusive,
        _ => Outcome::Genuine,
    }
}

fn files(dir: &Path, args: &Value) -> Vec<File> {
    args.get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|f| File::from(dir.join(f)))
        .collect()
}

/// Plays one step through the SDK and gives back what it returned, as JSON.
async fn play(client: &Unforged, dir: &Path, call: &str, a: &Value) -> Result<Value, Error> {
    let loupe = client.loupe();
    let cases = loupe.cases();
    let to_json = |v: &dyn erased::Ser| v.json();
    Ok(match call {
        "loupe.check" => {
            let r = loupe.check(files(dir, a), LoupeOptions::default()).await?;
            json!({ "check_id": r.check_id, "result": r.result.raw })
        }
        "loupe.checks.create" => {
            loupe
                .checks()?
                .create(files(dir, a), &LoupeOptions::default())
                .await?
                .raw
        }
        "loupe.checks.get" => loupe.checks()?.get(s(a, "check_id")).await?.raw,
        "loupe.checks.review" | "loupe.review" => {
            loupe
                .review(s(a, "check_id"), outcome(s(a, "outcome")), s(a, "note"))
                .await?
                .raw
        }
        "loupe.summary" | "loupe.checks.summary" => json!({ "summary": loupe
            .summary(s(a, "check_id"))
            .await?
            .map(|x| x.extra) }),
        "loupe.cases.open" => {
            let app = a.get("applicant").cloned().unwrap_or(Value::Null);
            let mut c = NewCase::new(s(&app, "name"), s(a, "fraud_type"));
            if !s(&app, "reference").is_empty() {
                c = c.reference(s(&app, "reference"));
            }
            if !s(&app, "email").is_empty() {
                c = c.email(s(&app, "email"));
            }
            to_json(&cases.open(c).await?)
        }
        "loupe.cases.get" => to_json(&cases.get(s(a, "case_id")).await?),
        "loupe.cases.list" => {
            let p = cases.list(&CaseFilters::default()).await?;
            json!({ "cases": p.items.iter().map(|c| c.json()).collect::<Vec<_>>(), "next_cursor": p.next_cursor })
        }
        "loupe.cases.add_round" => {
            let replaces: Vec<Option<Replaces>> = a
                .get("replaces")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|r| {
                    r.as_object().map(|o| {
                        Replaces::new(
                            o["round"].as_u64().unwrap_or(0) as u32,
                            o["index"].as_u64().unwrap_or(0) as u32,
                        )
                    })
                })
                .collect();
            cases
                .add_round(
                    s(a, "case_id"),
                    files(dir, a),
                    &replaces,
                    LoupeOptions::default(),
                )
                .await?
                .raw
        }
        "loupe.cases.ask_for_more" => {
            let asks: Vec<&str> = a
                .get("asks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let send = a.get("send").and_then(Value::as_bool).unwrap_or(true);
            to_json(
                &cases
                    .ask_for_more(
                        s(a, "case_id"),
                        &asks,
                        a.get("note").and_then(Value::as_str),
                        a.get("days").and_then(Value::as_u64).map(|d| d as u32),
                        send,
                    )
                    .await?,
            )
        }
        "loupe.cases.suggestions" => {
            json!({ "suggestions": cases.suggestions(s(a, "case_id")).await?.iter().map(|x| x.json()).collect::<Vec<_>>() })
        }
        "loupe.cases.review" => to_json(
            &cases
                .review(s(a, "case_id"), outcome(s(a, "outcome")), s(a, "note"))
                .await?,
        ),
        "webhooks.verify" => {
            let e = webhooks::construct_event(
                s(a, "payload").as_bytes(),
                a.get("header").and_then(Value::as_str),
                s(a, "secret"),
            )?;
            json!({ "id": e.id, "type": e.event_type, "data": e.data })
        }
        other => {
            return Err(Error::NotSupported(format!(
                "the Rust runner doesn't know the call {other} yet"
            )))
        }
    })
}

mod erased {
    pub trait Ser {
        fn json(&self) -> serde_json::Value;
    }
    impl<T: serde::Serialize> Ser for T {
        fn json(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap_or_default()
        }
    }
}
use erased::Ser as _;

fn at<'a>(v: &'a Value, dotted: &str) -> Option<&'a Value> {
    dotted
        .split('.')
        .try_fold(v, |v, k| match k.parse::<usize>() {
            Ok(i) => v.get(i),
            Err(_) => v.get(k),
        })
}

fn error_json(e: &Error) -> Value {
    json!({ "error": { "code": e.code(), "kind": format!("{e:?}").split(['(', ' ', '{']).next() } })
}

#[tokio::test]
async fn the_shared_scenarios_pass() {
    let Some(dir) = std::env::var_os("UNFORGED_CONFORMANCE_DIR").map(PathBuf::from) else {
        eprintln!("UNFORGED_CONFORMANCE_DIR isn't set, so the shared scenarios didn't run");
        return;
    };
    let (_standin, url) = start_standin(&dir);
    let http = reqwest_free::Http(url.clone());
    let mut failed: BTreeMap<String, String> = BTreeMap::new();
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir.join("scenarios"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    let mut ran = 0;
    for file in names {
        let sc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let modes: Vec<&str> = sc["modes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let name = sc["name"].as_str().unwrap_or_default().to_string();
        for mode in [("standin", Mode::Hosted), ("local", Mode::Offline)]
            .into_iter()
            .filter(|(m, _)| modes.contains(m))
            .map(|(_, mode)| mode)
        {
            http.post("/_conformance/scenario", &json!({ "name": name }));
            let mut b = Unforged::builder()
                .mode(mode)
                .api_key("unf_test_conformance")
                .max_retries(3);
            b = if mode == Mode::Hosted {
                b.base_url(&url)
            } else {
                b.local_url(&url)
            };
            if let Some(v) = sc["api_version"].as_str() {
                b = b.api_version(v);
            }
            let client = b.build().unwrap();
            ran += 1;
            for (i, step) in sc["steps"].as_array().into_iter().flatten().enumerate() {
                let call = step["call"].as_str().unwrap_or_default();
                let got = match play(&client, &dir, call, &step["args"]).await {
                    Ok(v) => v,
                    Err(e) => error_json(&e),
                };
                for (path, want) in step["expect"].as_object().into_iter().flatten() {
                    let have = at(&got, path);
                    if have != Some(want) {
                        failed.insert(
                            format!("{name} {mode:?} step {} ({call})", i + 1),
                            format!("{path}: wanted {want}, got {have:?}"),
                        );
                    }
                }
            }
        }
    }
    let report = http.get("/_conformance/report");
    eprintln!("ran {ran} scenarios; the stand-in reports {report}");
    assert!(failed.is_empty(), "scenarios failed: {failed:#?}");
}

/// Talks to the stand-in's own control endpoints with nothing but std.
mod reqwest_free {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    pub struct Http(pub String);

    impl Http {
        fn send(&self, method: &str, path: &str, body: &str) -> String {
            let host = self.0.trim_start_matches("http://").trim_end_matches('/');
            let mut s = TcpStream::connect(host).unwrap();
            write!(
                s,
                "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
        }

        pub fn post(&self, path: &str, body: &serde_json::Value) -> String {
            self.send("POST", path, &body.to_string())
        }

        pub fn get(&self, path: &str) -> String {
            self.send("GET", path, "")
        }
    }
}
