//! Fraud cases (UNF-1141): one applicant's documents over several rounds, so a firm can ask for
//! more and decide once it has seen everything.
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::error::{Error, Result};
use crate::files::{check_id, File};
use crate::http::{multipart, Part, Request, Transport};
use crate::model::decode;
use crate::page::Page;

use super::{check_parts, Introducer, LoupeCheck, LoupeOptions, Outcome};

/// Who the case is about.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct CaseApplicant {
    pub name: String,
    pub email: Option<String>,
    /// Your reference for them.
    pub reference: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How a new document compares with the one it replaces, by the details both show. A
/// difference isn't a finding on its own (a new statement covers new dates); it shows where to
/// look.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Comparison {
    pub same: Vec<String>,
    pub differ: Vec<String>,
    /// Details one of the two didn't show.
    pub unread: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A document in a round that takes the place of an earlier one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Replacement {
    /// The new document, by its index in this round.
    pub index: u32,
    pub replaces_round: u32,
    pub replaces_index: u32,
    /// Set once the round has been checked.
    pub comparison: Option<Comparison>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One round of documents in a case.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct CaseRound {
    /// From 1.
    pub round: u32,
    /// The check that looked at this round's documents.
    pub check_id: String,
    /// `queued`, `running`, `completed` or `failed`.
    pub status: String,
    pub created_at: String,
    /// How the documents came in, such as `upload_link` when the applicant uploaded them.
    pub channel: String,
    pub replaces: Vec<Replacement>,
    /// Documents of this round a later round replaced, by index. They're kept.
    pub replaced: Vec<u32>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// What someone decided about a case.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct CaseReview {
    /// `genuine`, `fraud` or `inconclusive`.
    pub outcome: String,
    pub note: Option<String>,
    /// The round the decision was made on.
    pub round: u32,
    pub by: String,
    pub at: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Something asked of the applicant in a case.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct CaseAsk {
    pub id: String,
    pub asks: Vec<String>,
    pub note: Option<String>,
    /// We emailed the applicant a link.
    pub sent: bool,
    pub created_at: String,
    /// `YYYY-MM-DD`: when the case comes back to you if nothing has arrived.
    pub chase_on: Option<String>,
    /// The applicant has sent documents back.
    pub answered: bool,
    /// The link, only in the answer to `ask_for_more` when it was sent.
    pub url: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Something Loupe suggests asking the applicant for, and why.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Suggestion {
    pub ask: String,
    pub why: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Something that happened in a case.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct CaseEvent {
    /// `opened`, `round_added`, `more_requested` or `decided`.
    pub action: String,
    pub by: String,
    pub round: Option<u32>,
    pub detail: Value,
    pub at: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// An upload link sent to the applicant, asking for more documents.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct DocumentRequest {
    pub id: String,
    /// The link to send the applicant; present once it's sent.
    pub url: Option<String>,
    pub asks: Vec<String>,
    pub note: Option<String>,
    pub applicant_name: Option<String>,
    pub applicant_email: Option<String>,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub sent_at: Option<String>,
    /// The check their documents went into, once they've sent them.
    pub check_id: Option<String>,
    /// How many files they've added so far.
    pub files: u32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A fraud case.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Case {
    pub id: String,
    pub applicant: CaseApplicant,
    pub introducer: Option<Introducer>,
    /// `mortgages`, `personal_lending`, `banking`, `motor_finance`, `bnpl`, `lettings` or
    /// `insurance_claims`.
    pub fraud_type: String,
    /// `to_decide`, `waiting` (for the applicant, until `chase_on`) or `decided`.
    pub status: String,
    /// The chase date passed with nothing back, so it's yours to decide again.
    pub nothing_back: bool,
    /// `YYYY-MM-DD`, while waiting.
    pub chase_on: Option<String>,
    pub rounds: Vec<CaseRound>,
    pub requests: Vec<CaseAsk>,
    pub review: Option<CaseReview>,
    /// Your matter, when the case belongs to one.
    pub matter_id: Option<String>,
    pub created_by: String,
    pub created_at: String,
    /// What happened, in order (only when you get one case).
    pub history: Vec<CaseEvent>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Case {
    /// The latest round, if there is one.
    pub fn latest_round(&self) -> Option<&CaseRound> {
        self.rounds.iter().max_by_key(|r| r.round)
    }
}

/// A new case.
#[derive(Debug, Clone, Default)]
pub struct NewCase {
    pub name: String,
    pub email: Option<String>,
    pub reference: Option<String>,
    pub introducer: Option<Introducer>,
    /// The kind of lending or cover the case is about: `mortgages`, `personal_lending`,
    /// `banking`, `motor_finance`, `bnpl`, `lettings` or `insurance_claims`.
    pub fraud_type: String,
    pub matter_id: Option<String>,
}

impl NewCase {
    /// A case about this applicant, for this kind of lending or cover, such as `mortgages`.
    pub fn new(name: impl Into<String>, fraud_type: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            fraud_type: fraud_type.into(),
            ..Self::default()
        }
    }

    pub fn email(mut self, email: impl Into<String>) -> Self {
        self.email = Some(email.into());
        self
    }

    pub fn reference(mut self, reference: impl Into<String>) -> Self {
        self.reference = Some(reference.into());
        self
    }

    pub fn introducer(mut self, introducer: Introducer) -> Self {
        self.introducer = Some(introducer);
        self
    }

    pub fn matter(mut self, matter_id: impl Into<String>) -> Self {
        self.matter_id = Some(matter_id.into());
        self
    }
}

/// Which earlier document a new one takes the place of, so the two are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Replaces {
    pub round: u32,
    /// The document's index in that round's check.
    pub index: u32,
}

impl Replaces {
    pub fn new(round: u32, index: u32) -> Self {
        Self { round, index }
    }
}

/// Which cases to list.
#[derive(Debug, Clone, Default)]
pub struct CaseFilters {
    /// `to_decide`, `waiting` or `decided`.
    pub status: Option<String>,
    /// Only the cases of this matter.
    pub matter_id: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

/// Fraud cases, the same online and offline (through the local API).
#[derive(Debug, Clone, Copy)]
pub struct Cases<'a> {
    pub(crate) http: &'a Transport,
}

fn case_id_ok(id: &str) -> Result<&str> {
    check_id(id, "case id")
}

impl Cases<'_> {
    /// Open a case for an applicant.
    pub async fn open(&self, case: NewCase) -> Result<Case> {
        if case.name.trim().is_empty() {
            return Err(Error::invalid("a case needs the applicant's name"));
        }
        if case.fraud_type.trim().is_empty() {
            return Err(Error::invalid(
                "a case needs its fraud type, such as mortgages or personal_lending",
            ));
        }
        let mut body = json!({
            "applicant": { "name": case.name, "email": case.email, "reference": case.reference },
        });
        if let Some(i) = case.introducer {
            body["introducer"] = json!({ "id": i.id, "name": i.name });
        }
        body["fraud_type"] = json!(case.fraud_type);
        if let Some(m) = case.matter_id {
            body["matter_id"] = json!(m);
        }
        let r = Request::post("/loupe/cases").json(crate::model::strip_nulls(body));
        decode(self.http.json(r).await?)
    }

    /// One page of cases, newest first.
    pub async fn list(&self, filters: &CaseFilters) -> Result<Page<Case>> {
        let r = Request::get("/loupe/cases")
            .opt("status", filters.status.as_ref())
            .opt("matter_id", filters.matter_id.as_ref())
            .opt("cursor", filters.cursor.as_ref())
            .opt("limit", filters.limit);
        let v = self.http.json(r).await?;
        Ok(Page {
            items: crate::model::list(&v, "cases")?,
            next_cursor: crate::json::s(&v, "next_cursor").filter(|c| !c.is_empty()),
        })
    }

    pub async fn get(&self, case_id: &str) -> Result<Case> {
        let r = Request::get(format!("/loupe/cases/{}", case_id_ok(case_id)?));
        decode(self.http.json(r).await?)
    }

    /// Add a round of documents. `replaces` has one entry per file: the earlier document it takes
    /// the place of, or `None` for a new one. Pass an empty list when nothing is replaced.
    pub async fn add_round<I, F>(
        &self,
        case_id: &str,
        files: I,
        replaces: &[Option<Replaces>],
        options: LoupeOptions,
    ) -> Result<LoupeCheck>
    where
        I: IntoIterator<Item = F>,
        F: Into<File>,
    {
        let path = format!("/loupe/cases/{}/rounds", case_id_ok(case_id)?);
        let files: Vec<File> = files.into_iter().map(Into::into).collect();
        if files.is_empty() {
            return Err(Error::invalid("a round needs at least one document"));
        }
        let mut parts = check_parts(files, &options).await?;
        if !replaces.is_empty() {
            let sent = parts.iter().filter(|p| p.name == "file").count();
            if replaces.len() != sent {
                return Err(Error::invalid(format!(
                    "replaces has {} entries but the round has {sent} documents: give one per document, None for a new one",
                    replaces.len()
                )));
            }
            let v: Vec<Value> = replaces
                .iter()
                .map(|r| match r {
                    Some(r) => json!({ "round": r.round, "index": r.index }),
                    None => Value::Null,
                })
                .collect();
            parts.push(Part::json("replaces", &Value::Array(v)));
        }
        let (ct, body) = multipart(parts);
        let v = self.http.json(Request::post(path).raw(ct, body)).await?;
        Ok(LoupeCheck::from_json(&v))
    }

    /// Ask the applicant for more documents. With `send`, we email them a link and the case
    /// waits `days` (1 to 7, else 7) for them; without, the ask is only recorded.
    pub async fn ask_for_more(
        &self,
        case_id: &str,
        asks: &[&str],
        note: Option<&str>,
        days: Option<u32>,
        send: bool,
    ) -> Result<CaseAsk> {
        if asks.is_empty() {
            return Err(Error::invalid("say what you'd like the applicant to send"));
        }
        if days.is_some_and(|d| !(1..=7).contains(&d)) {
            return Err(Error::invalid("days is from 1 to 7"));
        }
        let r = Request::post(format!("/loupe/cases/{}/requests", case_id_ok(case_id)?)).json(
            crate::model::strip_nulls(
                json!({ "asks": asks, "note": note, "days": days, "send": send }),
            ),
        );
        decode(self.http.json(r).await?)
    }

    /// What Loupe suggests asking the applicant for, from what the rounds so far found.
    pub async fn suggestions(&self, case_id: &str) -> Result<Vec<Suggestion>> {
        let r = Request::get(format!("/loupe/cases/{}/suggestions", case_id_ok(case_id)?));
        crate::model::list(&self.http.json(r).await?, "suggestions")
    }

    /// Record what was decided about the case, and why.
    pub async fn review(&self, case_id: &str, outcome: Outcome, note: &str) -> Result<Case> {
        let r = Request::post(format!("/loupe/cases/{}/review", case_id_ok(case_id)?))
            .json(json!({ "outcome": outcome.as_str(), "note": note }));
        decode(self.http.json(r).await?)
    }
}
