//! The fraud network: matches with other members' checks, challenges, conversations and alerts.
use reqwest::Method;
use serde_json::{json, Map, Value};

use super::LoupeCheck;
use crate::error::Result;
use crate::files::check_id;
use crate::http::{Request, Transport};

/// The fraud network (online only).
#[derive(Debug, Clone, Copy)]
pub struct Network<'a> {
    pub(crate) http: &'a Transport,
}

fn id(v: &str, what: &str) -> Result<String> {
    Ok(check_id(v, what)?.to_string())
}

impl Network<'_> {
    /// How you take part.
    pub async fn settings(&self) -> Result<Value> {
        self.http
            .json(Request::get("/loupe/network/settings"))
            .await
    }

    /// Take part `off`, `anonymous` or `known`, with who other members can contact.
    pub async fn set_mode(
        &self,
        mode: &str,
        contact_name: Option<&str>,
        contact_email: Option<&str>,
    ) -> Result<Value> {
        let r = Request::new(Method::PUT, "/loupe/network/settings").json(json!({
            "mode": mode,
            "contact_name": contact_name,
            "contact_email": contact_email,
        }));
        self.http.json(r).await
    }

    /// Your checks with a network match, undecided ones only unless `decided`.
    pub async fn matches(&self, decided: bool, limit: Option<u32>) -> Result<Vec<Value>> {
        let r = Request::get("/loupe/network/matches")
            .opt("decided", decided.then_some(true))
            .opt("limit", limit);
        Ok(crate::json::arr(&self.http.json(r).await?, "matches").to_vec())
    }

    /// Tell us a match is wrong: `genuine`, `different` or `other`, and how you know.
    pub async fn challenge(
        &self,
        check: &str,
        mark: &str,
        reason: &str,
        detail: &str,
        decide_genuine: bool,
    ) -> Result<Value> {
        let r = Request::post(format!(
            "/loupe/checks/{}/network/challenge",
            id(check, "check id")?
        ))
        .json(json!({
            "mark": mark,
            "reason": reason,
            "detail": detail,
            "decide_genuine": decide_genuine,
        }));
        self.http.json(r).await
    }

    /// Answer a challenge of your decision: `confirmed`, `genuine` or `inconclusive`.
    pub async fn answer_challenge(
        &self,
        challenge_id: &str,
        check: &str,
        answer: &str,
        reason: &str,
    ) -> Result<LoupeCheck> {
        let r = Request::post(format!(
            "/loupe/network/challenges/{}/answer",
            id(challenge_id, "challenge id")?
        ))
        .json(json!({ "check_id": check, "answer": answer, "reason": reason }));
        Ok(LoupeCheck::from_json(&self.http.json(r).await?))
    }

    pub async fn conversations(&self) -> Result<Value> {
        self.http
            .json(Request::get("/loupe/network/conversations"))
            .await
    }

    pub async fn conversation(&self, conversation_id: &str) -> Result<Value> {
        self.http
            .json(Request::get(conv(conversation_id, "")?))
            .await
    }

    /// Write to the organisation behind a match.
    pub async fn start_conversation(
        &self,
        check: &str,
        mark: &str,
        to: &str,
        message: &str,
    ) -> Result<Value> {
        let r = Request::post("/loupe/network/conversations").json(json!({
            "check_id": check,
            "mark": mark,
            "to": to,
            "message": message,
        }));
        self.http.json(r).await
    }

    /// Write in a conversation.
    pub async fn write(&self, conversation_id: &str, message: &str) -> Result<Value> {
        let r =
            Request::post(conv(conversation_id, "/messages")?).json(json!({ "message": message }));
        self.http.json(r).await
    }

    /// Share the details of your case: what you base it on, and a document of a check by index.
    pub async fn share(
        &self,
        conversation_id: &str,
        basis: &str,
        details: &str,
        document: Option<(&str, u32)>,
    ) -> Result<Value> {
        let mut body = Map::new();
        body.insert("basis".into(), json!(basis));
        body.insert("details".into(), json!(details));
        if let Some((check, index)) = document {
            body.insert("check_id".into(), json!(check));
            body.insert("index".into(), json!(index));
        }
        let r = Request::post(conv(conversation_id, "/messages")?).json(Value::Object(body));
        self.http.json(r).await
    }

    /// `accept`, `decline`, `close` or `report` a conversation.
    pub async fn act(
        &self,
        conversation_id: &str,
        action: &str,
        reason: Option<&str>,
    ) -> Result<Value> {
        let r = Request::post(conv(conversation_id, "/action")?).json(crate::model::strip_nulls(
            json!({ "action": action, "reason": reason }),
        ));
        self.http.json(r).await
    }

    /// A page of a document shared with you, as a PNG.
    pub async fn shared_page(
        &self,
        conversation_id: &str,
        message: u32,
        page: u32,
    ) -> Result<Vec<u8>> {
        let r = Request::get(conv(
            conversation_id,
            &format!("/messages/{message}/pages/{page}"),
        )?)
        .accept("image/png");
        self.http.bytes(r).await
    }

    pub async fn alerts(&self) -> Result<Vec<Value>> {
        let v = self
            .http
            .json(Request::get("/loupe/network/alerts"))
            .await?;
        Ok(crate::json::arr(&v, "alerts").to_vec())
    }

    pub async fn reply_to_alert(&self, alert_id: &str, message: &str) -> Result<Value> {
        let r = Request::post(format!(
            "/loupe/network/alerts/{}/reply",
            id(alert_id, "alert id")?
        ))
        .json(json!({ "message": message }));
        self.http.json(r).await
    }
}

fn conv(conversation_id: &str, rest: &str) -> Result<String> {
    Ok(format!(
        "/loupe/network/conversations/{}{rest}",
        id(conversation_id, "conversation id")?
    ))
}
