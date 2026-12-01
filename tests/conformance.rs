//! The shared conformance suite (UNF-1147): every SDK plays the same scenarios against the
//! stand-in API. Point `UNFORGED_CONFORMANCE_DIR` at the suite's folder (the platform repo's
//! `conformance/`, or the unpacked `conformance-<version>.tar.gz`); without it this test says so
//! and passes, so the rest of the tests still run anywhere.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::{json, Value};
use unforged::loupe::{CaseFilters, LoupeFilters, LoupeOptions, NewCase, Outcome, Replaces};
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
    let out = child.stdout.take().unwrap();
    BufReader::new(out).read_line(&mut line).unwrap();
    let standin = StandIn(child);
    // "conformance <version> stand-in on http://127.0.0.1:PORT"
    let url = line
        .find("http://")
        .map(|i| line[i..].trim().to_string())
        .unwrap_or_else(|| panic!("the stand-in said {line:?}"));
    (standin, url)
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
            let mut o = LoupeOptions::default();
            if let Some(k) = a.get("idempotency_key").and_then(Value::as_str) {
                o = o.idempotency_key(k);
            }
            loupe.checks()?.create(files(dir, a), &o).await?.raw
        }
        "loupe.checks.list" => {
            let f = LoupeFilters {
                limit: a.get("limit").and_then(Value::as_u64).map(|n| n as u32),
                cursor: a.get("cursor").and_then(Value::as_str).map(str::to_string),
                ..LoupeFilters::default()
            };
            let p = loupe.checks()?.list(&f).await?;
            json!({ "checks": p.items.iter().map(|c| c.raw.clone()).collect::<Vec<_>>(), "next_cursor": p.next_cursor })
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
            let f = CaseFilters {
                status: a.get("status").and_then(Value::as_str).map(str::to_string),
                matter_id: a
                    .get("matter_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                cursor: a.get("cursor").and_then(Value::as_str).map(str::to_string),
                limit: a.get("limit").and_then(Value::as_u64).map(|n| n as u32),
            };
            let p = cases.list(&f).await?;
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
            let now = a.get("now").and_then(Value::as_u64).unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
            });
            let tolerance = std::time::Duration::from_secs(
                a.get("tolerance_s").and_then(Value::as_u64).unwrap_or(300),
            );
            match webhooks::verify_signature_at(
                s(a, "body").as_bytes(),
                a.get("header").and_then(Value::as_str),
                s(a, "secret"),
                tolerance,
                now,
            ) {
                Ok(()) => json!(true),
                Err(Error::WebhookSignature(_)) => json!(false),
                Err(e) => return Err(e),
            }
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

/// `value` with each `{{name}}` filled from what earlier steps saved.
fn fill(value: &Value, saved: &BTreeMap<String, Value>) -> Value {
    match value {
        Value::String(t) => {
            if let Some(name) = t.strip_prefix("{{").and_then(|r| r.strip_suffix("}}")) {
                if let Some(v) = saved.get(name) {
                    return v.clone();
                }
            }
            let mut out = t.clone();
            for (k, v) in saved {
                let with = v.as_str().map_or_else(|| v.to_string(), str::to_string);
                out = out.replace(&format!("{{{{{k}}}}}"), &with);
            }
            Value::String(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| fill(v, saved)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, v)| (k.clone(), fill(v, saved))).collect())
        }
        v => v.clone(),
    }
}

fn is_type(v: &Value, t: &str) -> bool {
    match t {
        "null" => v.is_null(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        _ => false,
    }
}

fn length(v: &Value) -> Option<usize> {
    v.as_array()
        .map(Vec::len)
        .or_else(|| v.as_str().map(|s| s.chars().count()))
}

/// Where `have` doesn't match `want`, as the suite's matchers read it (`conformance.py`'s
/// `match`): objects name only the keys they care about, and `$`-keys are matchers.
fn matches(want: &Value, have: &Value, at: &str, out: &mut Vec<String>) {
    let here = if at.is_empty() { "the answer" } else { at };
    match want {
        Value::Object(o) if o.keys().any(|k| k.starts_with('$')) => {
            for (k, w) in o {
                let ok = match k.as_str() {
                    "$type" => match w {
                        Value::Array(ts) => ts
                            .iter()
                            .filter_map(Value::as_str)
                            .any(|t| is_type(have, t)),
                        t => is_type(have, t.as_str().unwrap_or_default()),
                    },
                    "$match" => have.as_str().is_some_and(|h| {
                        regex::Regex::new(w.as_str().unwrap_or_default())
                            .is_ok_and(|r| r.is_match(h))
                    }),
                    "$in" => w.as_array().is_some_and(|a| a.contains(have)),
                    "$present" => !have.is_null(),
                    "$absent" => have.is_null(),
                    "$contains" => have.as_array().is_some_and(|a| {
                        a.iter().any(|x| {
                            let mut o = Vec::new();
                            matches(w, x, "", &mut o);
                            o.is_empty()
                        })
                    }),
                    "$len" => length(have).is_some_and(|n| Some(n as u64) == w.as_u64()),
                    "$min_len" => length(have).is_some_and(|n| n as u64 >= w.as_u64().unwrap_or(0)),
                    "$nullable" => {
                        if !have.is_null() {
                            matches(w, have, at, out);
                        }
                        true
                    }
                    other => {
                        out.push(format!(
                            "the suite uses a matcher the runner doesn't know: {other}"
                        ));
                        true
                    }
                };
                if !ok {
                    out.push(format!("{here} should pass {k} {w}, but is {have}"));
                }
            }
        }
        Value::Object(o) => {
            if !have.is_object() {
                out.push(format!("{here} should be an object, not {have}"));
                return;
            }
            for (k, w) in o {
                let next = if at.is_empty() {
                    k.clone()
                } else {
                    format!("{at}.{k}")
                };
                matches(w, have.get(k).unwrap_or(&Value::Null), &next, out);
            }
        }
        Value::Array(a) => match have.as_array() {
            Some(h) if h.len() == a.len() => {
                for (i, (w, x)) in a.iter().zip(h).enumerate() {
                    matches(w, x, &format!("{at}[{i}]"), out);
                }
            }
            _ => out.push(format!("{here} should be {want}, not {have}")),
        },
        w if w != have => out.push(format!("{here} should be {want}, not {have}")),
        _ => {}
    }
}

/// What a step's `expect` says the SDK must hand back, held against what it did.
fn check(expect: &Value, got: &Result<Value, Error>) -> Vec<String> {
    let mut out = Vec::new();
    let status = expect.get("status").and_then(Value::as_u64);
    match got {
        Err(e) => {
            let api = e.api();
            let want_error = expect
                .get("error")
                .cloned()
                .or_else(|| status.filter(|s| *s >= 400).map(|s| json!({ "status": s })));
            match want_error {
                Some(w) => {
                    let have = json!({
                        "code": e.code(),
                        "status": api.and_then(|a| a.status),
                    });
                    matches(&w, &have, "error", &mut out);
                }
                None => out.push(format!("the SDK gave back an error: {e} ({e:?})")),
            }
        }
        Ok(v) => {
            if let Some(w) = expect.get("result") {
                matches(w, v, "result", &mut out);
            } else if expect.get("error").is_some() || status.is_some_and(|s| s >= 400) {
                out.push(format!("the SDK should have given back an error, not {v}"));
            } else if let Some(w) = expect.get("body") {
                // the answer's status and headers stay inside the SDK; its body is what it gives
                matches(w, v, "body", &mut out);
            }
        }
    }
    out
}

/// The client a step calls with: the scenario's version and key, unless the step's own `key`
/// or `api_version` says otherwise.
fn client_for(url: &str, mode: Mode, sc: &Value, args: &Value) -> Result<Unforged, Error> {
    let mut b = Unforged::builder().mode(mode).max_retries(3);
    b = match args.get("key") {
        Some(Value::Null) => b,
        Some(Value::String(k)) => b.api_key(k),
        _ => b.api_key("unf_test_conformance"),
    };
    b = if mode == Mode::Hosted {
        b.base_url(url)
    } else {
        b.local_url(url)
    };
    let version = args
        .get("api_version")
        .or_else(|| sc.get("api_version"))
        .and_then(Value::as_str);
    if let Some(v) = version {
        b = b.api_version(v);
    }
    b.build()
}

#[tokio::test]
async fn the_shared_scenarios_pass() {
    let Some(dir) = std::env::var_os("UNFORGED_CONFORMANCE_DIR").map(PathBuf::from) else {
        eprintln!("UNFORGED_CONFORMANCE_DIR isn't set, so the shared scenarios didn't run");
        return;
    };
    let (_standin, url) = start_standin(&dir);
    let http = reqwest_free::Http(url.clone());
    let mut failed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir.join("scenarios"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    let run = format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    );
    let mut ran = 0;
    for file in names {
        let sc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let name = sc["name"].as_str().unwrap_or_default().to_string();
        let steps: Vec<Value> = sc["steps"].as_array().cloned().unwrap_or_default();
        if steps.iter().any(|s| s["call"] == "http.post") {
            // a raw call the SDK never makes itself, so there's nothing of the SDK's to test
            skipped.push(format!("{name}: a raw HTTP call"));
            continue;
        }
        let listed: Vec<&str> = sc["modes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut modes = Vec::new();
        if listed.iter().any(|m| *m == "online" || *m == "standin") {
            modes.push(Mode::Hosted);
        }
        if listed.contains(&"offline") {
            modes.push(Mode::Offline);
        }
        for mode in modes {
            let label = format!("{name} ({mode:?})");
            http.post("/_conformance/scenario", &json!({ "name": name }));
            ran += 1;
            let mut saved: BTreeMap<String, Value> = BTreeMap::from([("run".into(), json!(run))]);
            let mut errs = Vec::new();
            let mut refused_before_sending = false;
            for (i, step) in steps.iter().enumerate() {
                // a step the next one retries is made once, by that next step's call
                if steps.get(i + 1).is_some_and(|n| n["retry"] == true) {
                    continue;
                }
                let call = step["call"].as_str().unwrap_or_default();
                let args = fill(&step["args"], &saved);
                let got = match client_for(&url, mode, &sc, &args) {
                    Ok(client) => play(&client, &dir, call, &args).await,
                    Err(e) => {
                        // online the SDK won't make a client without a key: it says so with
                        // the API's own `unauthorized`, and nothing is sent
                        refused_before_sending = true;
                        Err(e)
                    }
                };
                let mut expect = fill(&step["expect"], &saved);
                if refused_before_sending {
                    // nothing was sent, so there's no answer's status to hand back
                    if let Some(e) = expect.get_mut("error").and_then(Value::as_object_mut) {
                        e.remove("status");
                    }
                }
                for e in check(&expect, &got) {
                    errs.push(format!("step {} ({call}): {e}", i + 1));
                }
                if let Ok(v) = &got {
                    for (k, path) in step["save"].as_object().into_iter().flatten() {
                        let path = path.as_str().unwrap_or_default();
                        let path = path.strip_prefix("body.").unwrap_or(path);
                        if let Some(x) = at(v, path) {
                            saved.insert(k.clone(), x.clone());
                        }
                    }
                }
            }
            let report: Value =
                serde_json::from_str(&http.get("/_conformance/report")).unwrap_or_default();
            if report["passed"] != true && !(refused_before_sending && report["seen"] == 0) {
                for f in report["failures"].as_array().into_iter().flatten() {
                    errs.push(format!("the stand-in: {}", f.as_str().unwrap_or_default()));
                }
            }
            if !errs.is_empty() {
                failed.insert(label, errs);
            }
        }
    }
    eprintln!("ran {ran} scenario plays; skipped {skipped:?}");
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
