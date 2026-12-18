//! The rest of Loupe through the API: summaries, upload links, introducers, the overview, your
//! settings and policies, documents and pages, evidence for Folio, embeds and webhooks.
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::error::{Error, Result};
use crate::files::check_id;
use crate::http::{Request, Transport};
use crate::model::{decode, list};
use crate::webhook_endpoints::Webhooks;

use super::cases::DocumentRequest;
use super::{Introducer, LoupeCheck};

fn check_id_ok(id: &str) -> Result<&str> {
    check_id(id, "check id")
}

/// A short write-up of a check for the person deciding: what looks wrong, what's fine, and what
/// to ask.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub wrong: String,
    pub fine: String,
    pub questions: Vec<String>,
    pub written_at: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One introducer's figures, or the whole organisation's.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct IntroducerFigures {
    pub id: Option<String>,
    pub name: Option<String>,
    pub checks: u64,
    pub flagged: u64,
    pub flagged_share: f64,
    pub forged: u64,
    /// How many different made-up templates their documents came from.
    pub template_families: u64,
    /// Too few checks to say much yet.
    pub few: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How each introducer's documents compare with the rest.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Introducers {
    pub days: u32,
    pub organisation: IntroducerFigures,
    pub introducers: Vec<IntroducerFigures>,
    /// The flagged share above which an introducer is flagged to you, when set.
    pub alert_share: Option<f64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A count in the overview.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OverviewCount {
    pub key: String,
    pub name: Option<String>,
    pub checks: u64,
    pub flagged: u64,
    pub flagged_share: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How often a finding was overruled by the people deciding.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OverviewFinding {
    pub code: String,
    pub checks: u64,
    pub decided: u64,
    pub overruled: u64,
    pub overruled_share: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Your checks over a period: totals, over time, and by kind, issuer, channel and introducer.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Overview {
    pub days: u32,
    /// `day` or `week`.
    pub bucket: String,
    pub totals: Value,
    pub over_time: Vec<OverviewCount>,
    pub by_kind: Vec<OverviewCount>,
    pub by_issuer: Vec<OverviewCount>,
    pub by_channel: Vec<OverviewCount>,
    pub by_introducer: Vec<OverviewCount>,
    pub findings: Vec<OverviewFinding>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// An upload link to send an applicant.
#[derive(Debug, Clone, Default)]
pub struct NewRequest {
    pub applicant_name: String,
    pub applicant_email: Option<String>,
    /// What to ask for, such as `three months of bank statements`.
    pub asks: Vec<String>,
    pub note: Option<String>,
    /// How many days the link lasts.
    pub days: Option<u32>,
    pub introducer: Option<Introducer>,
    /// Your reference for the applicant.
    pub applicant: Option<String>,
    /// What the applicant told you; they can add to it on their upload page.
    pub declared: Option<super::Declared>,
}

/// The person giving the applicant part of their deposit, asked for their own documents.
#[derive(Debug, Clone, Default)]
pub struct NewGiver {
    pub giver_name: String,
    /// Leave it out to pass the link on yourself.
    pub giver_email: Option<String>,
    /// Needed only when the check or link doesn't already have the applicant's name.
    pub applicant_name: Option<String>,
    /// How long the link lasts, up to 7 days.
    pub days: Option<u32>,
}

impl NewGiver {
    pub fn named(giver_name: impl Into<String>) -> Self {
        Self {
            giver_name: giver_name.into(),
            ..Self::default()
        }
    }

    pub fn email(mut self, email: impl Into<String>) -> Self {
        self.giver_email = Some(email.into());
        self
    }

    pub fn days(mut self, days: u32) -> Self {
        self.days = Some(days);
        self
    }

    fn to_json(&self) -> Result<Value> {
        if self.giver_name.trim().is_empty() {
            return Err(Error::invalid("a giver's link needs the giver's name"));
        }
        Ok(crate::model::strip_nulls(json!({
            "giver_name": self.giver_name,
            "giver_email": self.giver_email,
            "applicant_name": self.applicant_name,
            "days": self.days,
        })))
    }
}

impl NewRequest {
    pub fn to(applicant_name: impl Into<String>) -> Self {
        Self {
            applicant_name: applicant_name.into(),
            ..Self::default()
        }
    }

    pub fn email(mut self, email: impl Into<String>) -> Self {
        self.applicant_email = Some(email.into());
        self
    }

    pub fn ask(mut self, ask: impl Into<String>) -> Self {
        self.asks.push(ask.into());
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn days(mut self, days: u32) -> Self {
        self.days = Some(days);
        self
    }

    pub fn declared(mut self, declared: super::Declared) -> Self {
        self.declared = Some(declared);
        self
    }

    pub fn introducer(mut self, introducer: Introducer) -> Self {
        self.introducer = Some(introducer);
        self
    }

    pub fn reference(mut self, reference: impl Into<String>) -> Self {
        self.applicant = Some(reference.into());
        self
    }
}

/// Upload links: send an applicant a page to add their documents to (online only).
#[derive(Debug, Clone, Copy)]
pub struct Requests<'a> {
    pub(crate) http: &'a Transport,
}

impl Requests<'_> {
    /// Make an upload link; the answer carries the `url` to send.
    pub async fn create(&self, request: NewRequest) -> Result<DocumentRequest> {
        if request.applicant_name.trim().is_empty() {
            return Err(Error::invalid("an upload link needs the applicant's name"));
        }
        let mut body = json!({
            "applicant_name": request.applicant_name,
            "applicant_email": request.applicant_email,
            "asks": request.asks,
            "note": request.note,
            "days": request.days,
            "applicant": request.applicant,
        });
        if let Some(i) = request.introducer {
            body["introducer"] = json!({ "id": i.id, "name": i.name });
        }
        if let Some(d) = &request.declared {
            body["declared"] = d.to_json();
        }
        let r = Request::post("/loupe/requests").json(crate::model::strip_nulls(body));
        decode(self.http.json(r).await?)
    }

    /// Your upload links, newest first.
    pub async fn list(&self, limit: Option<u32>) -> Result<Vec<DocumentRequest>> {
        let v = self
            .http
            .json(Request::get("/loupe/requests").opt("limit", limit))
            .await?;
        list(&v, "requests")
    }

    /// A link for the person giving part of the deposit, for their statements and gift letter.
    pub async fn ask_giver(&self, request_id: &str, giver: NewGiver) -> Result<Value> {
        let r = Request::post(format!(
            "/loupe/requests/{}/givers",
            check_id(request_id, "request id")?
        ))
        .json(giver.to_json()?);
        self.http.json(r).await
    }
}

/// Where Loupe keeps a check's evidence in Folio.
#[derive(Debug, Clone, Default)]
pub struct KeepInFolio {
    pub folder: String,
    pub class: Option<String>,
    pub name: Option<String>,
}

/// A link to show a check inside your own system.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Embed {
    pub url: String,
    pub expires_at: String,
    pub origin: String,
    pub can_decide: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A file of checks and their evidence, kept in Folio for an audit.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AuditFile {
    pub id: String,
    pub record_id: String,
    pub folder: String,
    pub checks: Vec<String>,
    pub receipt: Value,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How rules would have changed past checks, before you save them.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RulesTried {
    pub checks: u64,
    pub changed: u64,
    pub now: Value,
    pub then: Value,
    pub examples: Vec<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A policy saved in your account.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SavedPolicy {
    pub policy: Value,
    pub created_by: String,
    pub created_at: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Loupe's account calls: settings, policies, the documents of a check, evidence and embeds
/// (online only).
#[derive(Debug, Clone, Copy)]
pub struct LoupeAccount<'a> {
    pub(crate) http: &'a Transport,
}

impl<'a> LoupeAccount<'a> {
    /// Your Loupe settings, as JSON (Folio filing, versions, embeds, summaries, alerts).
    pub async fn settings(&self) -> Result<Value> {
        self.http.json(Request::get("/loupe/settings")).await
    }

    /// Save your Loupe settings; send them whole, as `settings()` gave them.
    pub async fn save_settings(&self, settings: Value) -> Result<Value> {
        let r = Request::new(Method::PUT, "/loupe/settings").json(settings);
        self.http.json(r).await
    }

    /// The documents you ask every applicant for, and the rules about them.
    pub async fn document_policy(&self) -> Result<Value> {
        self.http.json(Request::get("/loupe/document-policy")).await
    }

    pub async fn save_document_policy(&self, rules: Value) -> Result<Value> {
        let r = Request::new(Method::PUT, "/loupe/document-policy").json(json!({ "rules": rules }));
        self.http.json(r).await
    }

    /// Your saved policies.
    pub async fn policies(&self) -> Result<Vec<SavedPolicy>> {
        let v = self.http.json(Request::get("/loupe/policies")).await?;
        list(&v, "policies")
    }

    /// A saved policy by name, at a version or the latest.
    pub async fn policy(&self, name: &str, version: Option<u32>) -> Result<SavedPolicy> {
        let r = Request::get(format!(
            "/loupe/policies/{}",
            check_id(name, "policy name")?
        ))
        .opt("version", version);
        decode(self.http.json(r).await?)
    }

    /// Save a policy (a new version when the name exists).
    pub async fn save_policy(&self, policy: Value) -> Result<SavedPolicy> {
        decode(
            self.http
                .json(Request::post("/loupe/policies").json(policy))
                .await?,
        )
    }

    /// See how rules would have changed your recent checks, without saving them.
    pub async fn try_rules(&self, rules: Value) -> Result<RulesTried> {
        let r = Request::post("/loupe/rules/try").json(json!({ "rules": rules }));
        decode(self.http.json(r).await?)
    }

    /// A document sent with a check, as it was sent.
    pub async fn document(&self, check_id: &str, index: u32) -> Result<Vec<u8>> {
        let r = Request::get(format!(
            "/loupe/checks/{}/documents/{index}",
            check_id_ok(check_id)?
        ))
        .accept("*/*");
        self.http.bytes(r).await
    }

    /// One page of a document as a PNG, from 1.
    pub async fn page(&self, check_id: &str, index: u32, page: u32) -> Result<Vec<u8>> {
        let r = Request::get(format!(
            "/loupe/checks/{}/documents/{index}/pages/{page}",
            check_id_ok(check_id)?
        ))
        .accept("image/png");
        self.http.bytes(r).await
    }

    /// Keep the check's evidence in Folio.
    pub async fn keep_in_folio(&self, check_id: &str, keep: KeepInFolio) -> Result<LoupeCheck> {
        let r = Request::post(format!("/loupe/checks/{}/folio", check_id_ok(check_id)?))
            .json(json!({ "folder": keep.folder, "class": keep.class, "name": keep.name }));
        Ok(LoupeCheck::from_json(&self.http.json(r).await?))
    }

    /// Keep several checks and their evidence together in Folio, for an audit.
    pub async fn audit_file(&self, checks: &[&str], folder: &str) -> Result<AuditFile> {
        let r =
            Request::post("/loupe/audit-files").json(json!({ "checks": checks, "folder": folder }));
        decode(self.http.json(r).await?)
    }

    /// A short-lived link that shows the check inside your own system, from `origin`.
    pub async fn embed(
        &self,
        check_id: &str,
        origin: &str,
        minutes: Option<u32>,
        can_decide: bool,
    ) -> Result<Embed> {
        let r = Request::post(format!("/loupe/checks/{}/embed", check_id_ok(check_id)?))
            .json(json!({ "origin": origin, "minutes": minutes, "can_decide": can_decide }));
        decode(self.http.json(r).await?)
    }

    /// The overview as a CSV file.
    pub async fn overview_csv(&self, days: Option<u32>) -> Result<Vec<u8>> {
        let r = Request::get("/loupe/overview.csv")
            .opt("days", days)
            .accept("text/csv");
        self.http.bytes(r).await
    }

    /// Ask a question about a check's sums, answered from its documents.
    pub async fn ask(&self, check_id: &str, question: &str) -> Result<String> {
        let r = Request::post(format!("/loupe/checks/{}/ask", check_id_ok(check_id)?))
            .json(json!({ "question": question }));
        let v = self.http.json(r).await?;
        Ok(crate::json::s(&v, "answer").unwrap_or_default())
    }

    /// A link for the person giving part of the deposit; what they send joins this check.
    pub async fn ask_giver(&self, check_id: &str, giver: NewGiver) -> Result<Value> {
        let r = Request::post(format!("/loupe/checks/{}/givers", check_id_ok(check_id)?))
            .json(giver.to_json()?);
        self.http.json(r).await
    }

    /// Everything a check holds about the `applicant` or the `giver`, as a zip, for when they ask
    /// you for their data.
    pub async fn personal_data(&self, check_id: &str, person: Option<&str>) -> Result<Vec<u8>> {
        let r = Request::get(format!(
            "/loupe/checks/{}/personal-data",
            check_id_ok(check_id)?
        ))
        .opt("for", person)
        .accept("application/zip");
        self.http.bytes(r).await
    }

    /// Where we send Loupe's events.
    pub fn webhooks(&self) -> Webhooks<'a> {
        Webhooks::new(self.http, "/loupe/webhooks")
    }
}

pub(crate) async fn summary(http: &Transport, check_id: &str) -> Result<Option<Summary>> {
    let r = Request::post(format!("/loupe/checks/{}/summary", check_id_ok(check_id)?));
    let v = http.json(r).await?;
    match v.get("summary") {
        Some(s) if s.is_object() => Ok(Some(decode(s.clone())?)),
        _ => Ok(None),
    }
}

pub(crate) async fn introducers(http: &Transport, days: Option<u32>) -> Result<Introducers> {
    decode(
        http.json(Request::get("/loupe/introducers").opt("days", days))
            .await?,
    )
}

pub(crate) async fn overview(http: &Transport, days: Option<u32>) -> Result<Overview> {
    decode(
        http.json(Request::get("/loupe/overview").opt("days", days))
            .await?,
    )
}
