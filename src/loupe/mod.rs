//! Loupe: check that documents haven't been altered or made up, through the API or offline.
mod api;
mod cases;
mod models;
mod network;
mod story;

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

pub use api::{
    AuditFile, Embed, IntroducerFigures, Introducers, KeepInFolio, LoupeAccount, NewGiver,
    NewRequest, Overview, OverviewCount, OverviewFinding, Requests, RulesTried, SavedPolicy,
    Summary,
};
pub use cases::{
    Case, CaseApplicant, CaseAsk, CaseEvent, CaseFilters, CaseReview, CaseRound, Cases, Comparison,
    DocumentRequest, NewCase, Replacement, Replaces, Suggestion,
};
pub use models::{
    Assurance, CheckedDocument, DocumentResult, LoupeCheck, LoupeReport, LoupeResult, Review,
    Signal,
};
pub use network::Network;
pub use story::{
    ApplicantKind, Commitments, Deposit, DepositPart, Figure, Income, IncomeSource, Job,
    MoneyStory, PayMonth, PayRow, StoryNote, Unconfirmed,
};

use crate::client::{Backend, OfflineSettings, Unforged};
use crate::error::{Error, Result};
use crate::files::{check_id, File};
use crate::http::{multipart, Part, Request, Transport};
use crate::nib::OfflineLicence;
use crate::offline::{on_disk, path_arg, write_private};
use crate::page::Page;
use crate::Policy;

const DEFAULT_WAIT: Duration = Duration::from_secs(300);

/// How to check documents.
#[derive(Debug, Clone, Default)]
pub struct LoupeOptions {
    /// A saved policy by name, or a policy in full (a JSON value or file).
    pub policy: Option<Policy>,
    /// Online: the Loupe version to check with, when it should be another than your
    /// organisation's.
    pub loupe_version: Option<String>,
    /// Offline: look up VAT, company and firm numbers and web addresses with their registers,
    /// through Unforged. Only those numbers and addresses are sent, never the document.
    pub lookups: bool,
    /// How long to wait for the answer.
    pub timeout: Option<Duration>,
    /// Online: your reference for the applicant.
    pub applicant: Option<String>,
    /// Online: the broker or introducer who sent the documents.
    pub introducer: Option<Introducer>,
    /// Online: what the applicant told you, to compare with the documents.
    pub declared: Option<Declared>,
    /// Your own `Idempotency-Key` for sending the documents, so sending them again with the same
    /// key gives back the same check. Without one, each call makes its own.
    pub idempotency_key: Option<String>,
}

/// A broker or introducer, by your own id for them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Introducer {
    pub id: String,
    pub name: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Introducer {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }

    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
}

/// What the applicant told you about themselves, all of it optional. Amounts are in pence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Declared {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postcode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yearly_income: Option<u64>,
    /// `salaried`, `variable`, `contractor`, `sole_trader`, `director`, `retired`, `benefits` or
    /// `landlord`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applicant_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_time_buyer: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub employer: Option<String>,
    /// Like `2021-04-06`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deposit: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deposit_sources: Vec<DepositSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monthly_commitments: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yearly_turnover: Option<u64>,
    /// The properties a landlord lets, by postcode or first line of the address.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<String>,
    /// On a joint application, the second applicant's own details.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joint: Option<Box<Declared>>,
}

/// Where part of the deposit comes from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DepositSource {
    /// `savings`, `gift`, `inheritance`, `property_sale`, `investments`, `lifetime_isa` or `other`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<u64>,
    /// For a gift, who is giving it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub giver: Option<String>,
}

impl DepositSource {
    pub fn new(kind: impl Into<String>, amount: u64) -> Self {
        Self {
            kind: kind.into(),
            amount: Some(amount),
            giver: None,
        }
    }

    pub fn gift(amount: u64, giver: impl Into<String>) -> Self {
        Self {
            kind: "gift".into(),
            amount: Some(amount),
            giver: Some(giver.into()),
        }
    }
}

impl Declared {
    pub(crate) fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

impl LoupeOptions {
    pub fn policy(mut self, policy: impl Into<Policy>) -> Self {
        self.policy = Some(policy.into());
        self
    }

    pub fn loupe_version(mut self, version: impl Into<String>) -> Self {
        self.loupe_version = Some(version.into());
        self
    }

    pub fn lookups(mut self, on: bool) -> Self {
        self.lookups = on;
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn applicant(mut self, reference: impl Into<String>) -> Self {
        self.applicant = Some(reference.into());
        self
    }

    pub fn introducer(mut self, introducer: Introducer) -> Self {
        self.introducer = Some(introducer);
        self
    }

    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    pub fn declared(mut self, declared: Declared) -> Self {
        self.declared = Some(declared);
        self
    }
}

/// What someone decided about a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Genuine,
    Fraud,
    Inconclusive,
}

impl Outcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Outcome::Genuine => "genuine",
            Outcome::Fraud => "fraud",
            Outcome::Inconclusive => "inconclusive",
        }
    }
}

/// Which checks to list.
#[derive(Debug, Clone, Default)]
pub struct LoupeFilters {
    /// `waiting` (still need someone to decide) or `decided`.
    pub queue: Option<String>,
    /// With `queue`: `me`, `nobody` or one member.
    pub assigned_to: Option<String>,
    /// A document name to look for.
    pub q: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

/// Loupe, through the API or offline: the same calls either way.
#[derive(Debug, Clone, Copy)]
pub struct Loupe<'a> {
    client: &'a Unforged,
}

impl<'a> Loupe<'a> {
    pub(crate) fn new(client: &'a Unforged) -> Self {
        Self { client }
    }

    /// Check documents sent together (a ZIP or a folder counts as several), and wait for what
    /// the check found.
    pub async fn check<I, F>(&self, files: I, options: LoupeOptions) -> Result<LoupeReport>
    where
        I: IntoIterator<Item = F>,
        F: Into<File>,
    {
        let files: Vec<File> = files.into_iter().map(Into::into).collect();
        if files.is_empty() {
            return Err(Error::invalid("there are no documents to check"));
        }
        match &*self.client.backend {
            Backend::Hosted(t) => {
                let checks = LoupeChecks { http: t };
                let timeout = options.timeout.unwrap_or(DEFAULT_WAIT);
                let created = checks.create(files, &options).await?;
                let done = checks.wait(&created.id, timeout).await?;
                if done.status == "failed" {
                    return Err(Error::CheckFailed {
                        kind: "failed".into(),
                        detail: done
                            .error
                            .unwrap_or_else(|| "the documents couldn't be checked".into()),
                        job_id: Some(done.id),
                    });
                }
                let result = done.result.ok_or_else(|| {
                    Error::Decode(format!("check {} finished without a result", done.id))
                })?;
                Ok(LoupeReport {
                    check_id: Some(done.id),
                    result,
                    licensed_to: None,
                    trial: false,
                    text_read: true,
                    register_lookups: true,
                    notices: Vec::new(),
                })
            }
            Backend::Offline(o) => check_offline(o, files, options).await,
        }
    }

    /// Checks through the API: queue, history, evidence packs and decisions. Offline these go
    /// to the local API (`unforged-loupe serve`), which answers in the same shapes.
    pub fn checks(&self) -> Result<LoupeChecks<'a>> {
        Ok(LoupeChecks {
            http: self.client.api(),
        })
    }

    /// Fraud cases: open one, add rounds of documents, ask for more and decide. Offline they go
    /// through the local API (`unforged-loupe serve`); you keep the case ids between runs.
    pub fn cases(&self) -> Cases<'a> {
        Cases {
            http: self.client.api(),
        }
    }

    /// Upload links to send applicants (online only).
    pub fn requests(&self) -> Result<Requests<'a>> {
        Ok(Requests {
            http: self.client.hosted(
                "upload links are pages we host, so they're online only: ask for the documents yourself and check them with check()",
            )?,
        })
    }

    /// Record what the person who looked at a check decided, and why. Offline this goes
    /// through the local API.
    pub async fn review(&self, check_id: &str, outcome: Outcome, note: &str) -> Result<LoupeCheck> {
        LoupeChecks {
            http: self.client.api(),
        }
        .review(check_id, outcome, note)
        .await
    }

    /// A short write-up of a check for the person deciding, or `None` when summaries are off.
    /// Offline this goes through the local API.
    pub async fn summary(&self, check_id: &str) -> Result<Option<Summary>> {
        api::summary(self.client.api(), check_id).await
    }

    /// How each introducer's documents compare, over the last `days` (online only).
    pub async fn introducers(&self, days: Option<u32>) -> Result<Introducers> {
        api::introducers(
            self.client.hosted(
                "introducer figures come from all your checks online, so they're online only",
            )?,
            days,
        )
        .await
    }

    /// Your checks over the last `days`, by kind, issuer, channel and introducer (online only).
    pub async fn overview(&self, days: Option<u32>) -> Result<Overview> {
        api::overview(
            self.client
                .hosted("the overview comes from all your checks online, so it's online only")?,
            days,
        )
        .await
    }

    /// Settings, policies, documents, Folio, embeds and webhooks (online only).
    pub fn account(&self) -> Result<LoupeAccount<'a>> {
        Ok(LoupeAccount {
            http: self
                .client
                .hosted("Loupe's settings and policies live in your Unforged account, so they're online only")?,
        })
    }

    /// The fraud network: matches with other members' checks, challenges, conversations and
    /// alerts (online only).
    pub fn network(&self) -> Result<Network<'a>> {
        Ok(Network {
            http: self.client.hosted(
                "the fraud network is shared between members online, so it's online only",
            )?,
        })
    }

    /// Who this offline copy is licensed to, what it can do, and until when (offline only).
    pub async fn licence(&self) -> Result<OfflineLicence> {
        match &*self.client.backend {
            Backend::Offline(o) => o.loupe()?.licence().await,
            Backend::Hosted(_) => Err(Error::not_supported("licence is for the offline binary")),
        }
    }
}

/// Loupe checks through the API.
#[derive(Debug, Clone, Copy)]
pub struct LoupeChecks<'a> {
    http: &'a Transport,
}

impl LoupeChecks<'_> {
    /// Send documents to be checked, without waiting.
    pub async fn create(&self, files: Vec<File>, options: &LoupeOptions) -> Result<LoupeCheck> {
        let parts = check_parts(files, options).await?;
        let (ct, body) = multipart(parts);
        let mut r = Request::post("/loupe/checks").raw(ct, body);
        if let Some(key) = &options.idempotency_key {
            r = r.idempotency_key(key);
        }
        Ok(LoupeCheck::from_json(&self.http.json(r).await?))
    }

    pub async fn get(&self, check_id: &str) -> Result<LoupeCheck> {
        let r = Request::get(format!("/loupe/checks/{}", check_id_ok(check_id)?));
        Ok(LoupeCheck::from_json(&self.http.json(r).await?))
    }

    /// Wait for a check to finish.
    pub async fn wait(&self, check_id: &str, timeout: Duration) -> Result<LoupeCheck> {
        let deadline = Instant::now() + timeout;
        let mut delay = self.http.poll_interval();
        loop {
            let c = self.get(check_id).await?;
            if c.done() {
                return Ok(c);
            }
            if Instant::now() + delay > deadline {
                return Err(Error::CheckTimeout {
                    message: format!(
                        "check {check_id} is still {} after {timeout:?}; it carries on, so wait for it again later",
                        c.status
                    ),
                    job_id: Some(check_id.to_string()),
                });
            }
            tokio::time::sleep(delay).await;
            delay = delay.mul_f64(1.5).min(Duration::from_secs(5));
        }
    }

    /// One page of checks, newest first (or by queue).
    pub async fn list(&self, filters: &LoupeFilters) -> Result<Page<LoupeCheck>> {
        let r = Request::get("/loupe/checks")
            .opt("queue", filters.queue.as_ref())
            .opt("assigned_to", filters.assigned_to.as_ref())
            .opt("q", filters.q.as_ref())
            .opt("cursor", filters.cursor.as_ref())
            .opt("limit", filters.limit);
        let v = self.http.json(r).await?;
        Ok(Page::from_json(&v, "checks", LoupeCheck::from_json))
    }

    /// The check as a PDF to keep with your case.
    pub async fn evidence(&self, check_id: &str) -> Result<Vec<u8>> {
        let r = Request::get(format!("/loupe/checks/{}/evidence", check_id_ok(check_id)?))
            .accept("application/pdf");
        self.http.bytes(r).await
    }

    /// Record what the person who looked at the documents decided, and why.
    pub async fn review(&self, check_id: &str, outcome: Outcome, note: &str) -> Result<LoupeCheck> {
        let r = Request::post(format!("/loupe/checks/{}/review", check_id_ok(check_id)?))
            .json(json!({ "outcome": outcome.as_str(), "note": note }));
        Ok(LoupeCheck::from_json(&self.http.json(r).await?))
    }

    /// Give the check to `me` or a member, or take it off whoever has it with `None`.
    pub async fn assign(&self, check_id: &str, to: Option<&str>) -> Result<LoupeCheck> {
        let r = Request::post(format!("/loupe/checks/{}/assign", check_id_ok(check_id)?))
            .json(json!({ "to": to }));
        Ok(LoupeCheck::from_json(&self.http.json(r).await?))
    }
}

/// The multipart parts for documents to check, shared by checks and case rounds.
pub(crate) async fn check_parts(files: Vec<File>, options: &LoupeOptions) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    for f in crate::files::expand(files)? {
        match f {
            File::Url(_) | File::PartName(_) => {
                return Err(Error::invalid(
                    "Loupe checks the documents you send: pass files or bytes",
                ))
            }
            f => {
                let (name, data) = f.read().await?;
                let name = name.unwrap_or_else(|| {
                    format!(
                        "document-{}{}",
                        parts.len() + 1,
                        crate::files::extension(&data)
                    )
                });
                parts.push(Part::file("file", name, data));
            }
        }
    }
    if let Some(p) = &options.policy {
        let v = match p {
            Policy::Named(n) => json!({ "name": n }),
            Policy::Json(v) => v.clone(),
            Policy::File(path) => {
                let data = tokio::fs::read(path).await?;
                serde_json::from_slice(&data).map_err(|e| {
                    Error::invalid(format!("{} isn't a policy: {e}", path.display()))
                })?
            }
        };
        parts.push(Part::json("policy", &v));
    }
    if let Some(v) = &options.loupe_version {
        parts.push(Part::text("loupe_version", v));
    }
    if let Some(a) = &options.applicant {
        parts.push(Part::text("applicant", a));
    }
    if let Some(i) = &options.introducer {
        parts.push(Part::json(
            "introducer",
            &crate::model::strip_nulls(json!({ "id": i.id, "name": i.name })),
        ));
    }
    if let Some(d) = &options.declared {
        parts.push(Part::json("declared", &d.to_json()));
    }
    Ok(parts)
}

fn check_id_ok(id: &str) -> Result<&str> {
    check_id(id, "check id")
}

async fn check_offline(
    o: &OfflineSettings,
    files: Vec<File>,
    opts: LoupeOptions,
) -> Result<LoupeReport> {
    if opts.loupe_version.is_some() {
        return Err(Error::not_supported(
            "offline, checks use the version of unforged-loupe you run",
        ));
    }
    let runner = o.loupe()?;
    let scratch = runner.scratch()?;
    let tmp = scratch.path();
    let mut args = vec!["check".to_string()];
    for (i, f) in files.iter().enumerate() {
        let p = match f {
            File::Path(p) if p.is_dir() => p.clone(),
            File::Bytes {
                name: Some(n),
                data,
            } => {
                let safe: String = n
                    .chars()
                    .map(|c| if c == '/' || c == '\\' { '-' } else { c })
                    .collect();
                let dir = tmp.join(format!("{}", i + 1));
                tokio::fs::create_dir(&dir).await?;
                let path = dir.join(safe);
                write_private(&path, data).await?;
                path
            }
            f => on_disk(f, tmp, &format!("document-{}", i + 1)).await?,
        };
        args.push(path_arg(&p));
    }
    if let Some(p) = opts.policy {
        let path = match p {
            Policy::File(p) => p,
            Policy::Json(v) => {
                let path = tmp.join("policy.json");
                write_private(&path, v.to_string().as_bytes()).await?;
                path
            }
            Policy::Named(_) => {
                return Err(Error::invalid(
                    "offline, the policy is a JSON file or value; saved policies live in your Unforged account",
                ))
            }
        };
        args.push("--policy".into());
        args.push(path_arg(&path));
    }
    if opts.lookups {
        args.push("--lookups".into());
    }
    let out = runner.run(args, opts.timeout, &[0]).await?;
    drop(scratch);
    let v: Value = serde_json::from_str(out.stdout.trim()).map_err(|_| Error::Offline {
        message: "the offline binary's answer wasn't JSON".into(),
        exit_code: Some(0),
        stderr: String::new(),
    })?;
    Ok(LoupeReport::from_offline(&v, out.notices))
}
