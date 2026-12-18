use std::path::Path;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::{change, day, rid, AccessReason, Approval, Change, FilingOptions, Folio, Receipt, Why};
use crate::error::{Error, Result};
use crate::files::seg;
use crate::http::{Request, Transport};
use crate::model::{decode, list};

/// A large upload, sent in parts.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Upload {
    pub id: String,
    /// `uploading`, `checking`, `filed`, `refused`, `failed` or `aborted`.
    pub state: String,
    pub folder: Option<String>,
    pub name: Option<String>,
    pub size: u64,
    pub part_size: u64,
    pub part_count: u32,
    pub max_parts_in_flight: Option<u32>,
    pub bytes_received: Option<u64>,
    pub record_id: Option<String>,
    pub error: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Upload {
    pub fn finished(&self) -> bool {
        !matches!(self.state.as_str(), "uploading" | "checking")
    }
}

/// An export of records, custody reports, integrity checks or the ledger, as a zip.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Export {
    pub id: String,
    /// `records`, `custody`, `integrity` or `ledger`.
    pub kind: String,
    /// `queued`, `running`, `ready`, `failed` or `expired`.
    pub state: String,
    pub records: u64,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub created_at_ms: i64,
    pub ready_at_ms: Option<i64>,
    pub expires_at_ms: Option<i64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// What an export takes in.
#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    pub kind: String,
    pub records: Vec<String>,
    pub folder: Option<String>,
    pub recursive: bool,
    pub matter: Option<String>,
    pub subject: Option<String>,
}

impl ExportOptions {
    /// `records`, `custody`, `integrity` or `ledger`.
    pub fn kind(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            ..Self::default()
        }
    }

    pub fn records<I: IntoIterator<Item = S>, S: Into<String>>(mut self, ids: I) -> Self {
        self.records = ids.into_iter().map(Into::into).collect();
        self
    }

    pub fn folder(mut self, folder: impl Into<String>, recursive: bool) -> Self {
        self.folder = Some(folder.into());
        self.recursive = recursive;
        self
    }

    pub fn matter(mut self, matter: impl Into<String>) -> Self {
        self.matter = Some(matter.into());
        self
    }

    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }
}

/// A short-lived download link for one record.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Link {
    pub id: String,
    pub record_id: String,
    pub url: String,
    pub expires_at_ms: i64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A record or folder kept out of colder storage.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Pin {
    pub id: String,
    /// `record` or `folder`.
    pub scope_kind: String,
    pub scope_value: String,
    pub reason_code: String,
    pub reason_text: Option<String>,
    pub pinned_by: String,
    pub pinned_at_ms: i64,
    pub ended_at_ms: Option<i64>,
    pub ended_by: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How fast to bring an archived record back, and for how long.
#[derive(Debug, Clone, Default)]
pub struct RestoreOptions {
    /// `standard` or `bulk`, as `folio.profiles()` lists them.
    pub speed: Option<String>,
    pub days: Option<u32>,
    pub notify_email: Option<String>,
}

/// Short-lived access for a regulator.
#[derive(Debug, Clone, Default)]
pub struct NewGrant {
    pub regulator: String,
    pub reference: String,
    pub people: Vec<String>,
    pub declaration: String,
    pub folders: Vec<String>,
    pub matters: Vec<String>,
    pub subjects: Vec<String>,
    pub hours: Option<u32>,
}

impl<'a> Folio<'a> {
    pub fn uploads(&self) -> Uploads<'a> {
        Uploads(self.0)
    }

    pub fn exports(&self) -> Exports<'a> {
        Exports(self.0)
    }

    pub fn pins(&self) -> Pins<'a> {
        Pins(self.0)
    }

    pub fn imports(&self) -> Imports<'a> {
        Imports(self.0)
    }

    /// This month's usage.
    pub async fn usage(&self) -> Result<Value> {
        self.0.json(Request::get("/folio/usage")).await
    }

    pub async fn usage_csv(&self) -> Result<Vec<u8>> {
        self.0
            .bytes(Request::get("/folio/usage.csv").accept("text/csv"))
            .await
    }

    /// The storage profiles you can keep records in, and what restoring costs.
    pub async fn profiles(&self) -> Result<Value> {
        self.0.json(Request::get("/folio/profiles")).await
    }

    /// Where Folio keeps your data and keys, and who can reach them.
    pub async fn residency(&self) -> Result<Value> {
        self.0.json(Request::get("/folio/residency")).await
    }

    /// The published key that signs the ledger's heads, for checking a custody report yourself.
    pub async fn head_key(&self) -> Result<super::HeadKey> {
        decode(self.0.json(Request::get("/folio/head-key")).await?)
    }

    /// Ask for short-lived regulator access; a colleague approves it.
    pub async fn request_grant(&self, g: NewGrant) -> Result<Value> {
        let body = crate::model::strip_nulls(json!({
            "regulator": g.regulator,
            "reference": g.reference,
            "people": g.people,
            "declaration": g.declaration,
            "folders": g.folders,
            "matters": g.matters,
            "subjects": g.subjects,
            "hours": g.hours,
        }));
        self.0.json(Request::post("/folio/grants").json(body)).await
    }

    pub async fn grants(&self) -> Result<Value> {
        self.0.json(Request::get("/folio/grants")).await
    }

    /// Restores, the open ones only if `open`.
    pub async fn restores(&self, open: bool, limit: Option<u32>) -> Result<Value> {
        let r = Request::get("/folio/restores")
            .opt("open", open.then_some(true))
            .opt("limit", limit);
        self.0.json(r).await
    }
}

impl super::Records<'_> {
    /// A link anyone holding it can download the record through, for `seconds`.
    pub async fn link(
        &self,
        record_id: &str,
        seconds: Option<u32>,
        reason: Option<AccessReason>,
    ) -> Result<Link> {
        let mut r = Request::post(format!("{}/link", rid(record_id)?))
            .json(crate::model::strip_nulls(json!({ "seconds": seconds })));
        if let Some(reason) = reason {
            r = reason.apply(r)?;
        }
        decode(self.0.json(r).await?)
    }

    /// Bring an archived record back so it can be read.
    pub async fn restore(
        &self,
        record_id: &str,
        o: RestoreOptions,
        reason: Option<AccessReason>,
    ) -> Result<Value> {
        let mut r =
            Request::post(format!("{}/restore", rid(record_id)?)).json(crate::model::strip_nulls(
                json!({ "speed": o.speed, "days": o.days, "notify_email": o.notify_email }),
            ));
        if let Some(reason) = reason {
            r = reason.apply(r)?;
        }
        self.0.json(r).await
    }

    /// Where the record is kept, and how its restore is going.
    pub async fn restore_status(&self, record_id: &str) -> Result<Value> {
        self.0
            .json(Request::get(format!("{}/restore", rid(record_id)?)))
            .await
    }
}

impl super::Folders<'_> {
    /// A folder, with its protection, holds and counts.
    pub async fn get(&self, path: &str) -> Result<Value> {
        self.0
            .json(Request::get("/folio/folders/detail").param("path", path))
            .await
    }

    /// Protect a folder, so moving records out of it or deleting needs a second person.
    pub async fn protect(&self, folder: &str, why: Why) -> Result<Value> {
        let mut body = why.fields()?;
        body.insert("folder".into(), json!(folder));
        self.0
            .json(Request::post("/folio/folders/protect").json(Value::Object(body)))
            .await
    }

    /// Ask to take a folder's protection off; a colleague approves it.
    pub async fn unprotect(&self, folder: &str, why: Why) -> Result<Approval> {
        let mut body = why.fields()?;
        body.insert("folder".into(), json!(folder));
        decode(
            self.0
                .json(Request::post("/folio/folders/unprotect").json(Value::Object(body)))
                .await?,
        )
    }

    /// Rename a folder; a protected one waits for approval.
    pub async fn rename(&self, path: &str, name: &str, why: Why) -> Result<Change<Value>> {
        let mut body = why.fields()?;
        body.insert("path".into(), json!(path));
        body.insert("name".into(), json!(name));
        let r = Request::post("/folio/folders/rename").json(Value::Object(body));
        change(self.0.send(r, &[]).await?)
    }
}

/// Large uploads, sent in parts straight to storage.
#[derive(Debug, Clone, Copy)]
pub struct Uploads<'a>(&'a Transport);

impl Uploads<'_> {
    /// File a large document from disk in parts, and wait until it's filed.
    pub async fn file(
        &self,
        path: impl AsRef<Path>,
        o: FilingOptions,
        timeout: Option<Duration>,
    ) -> Result<Receipt> {
        let path = path.as_ref();
        let own = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = o
            .name
            .clone()
            .or(own)
            .ok_or_else(|| Error::invalid("give the file a name to be filed under"))?;
        let size = tokio::fs::metadata(path).await?.len();
        let original_date = match &o.original_date {
            Some(d) => Some(day(d, "the original date")?.to_string()),
            None => None,
        };
        let body = crate::model::strip_nulls(json!({
            "folder": o.folder,
            "name": name,
            "class": o.retention_class,
            "matter": o.matter,
            "subject": o.subject,
            "source_system": o.source_system,
            "source_ref": o.source_ref,
            "original_date": original_date,
            "size": size,
        }));
        let mut start = Request::post("/folio/uploads").json(body);
        if let Some(k) = &o.idempotency_key {
            start = start.idempotency_key(k);
        }
        let up: Upload = decode(self.0.json(start).await?)?;
        let id = seg(&up.id, "upload id")?;
        let sent = self.send_parts(&id, path, &up).await;
        let (parts, whole) = match sent {
            Ok(p) => p,
            Err(e) => {
                let _ = self.stop(&up.id).await;
                return Err(e);
            }
        };
        let done =
            Request::post(format!("/folio/uploads/{id}/complete")).json(json!({ "parts": parts }));
        let mut up: Upload = decode(self.0.json(done).await?)?;
        let deadline = Instant::now() + timeout.unwrap_or(Duration::from_secs(600));
        while !up.finished() {
            if Instant::now() >= deadline {
                return Err(Error::CheckTimeout {
                    message: "the upload is still being checked; look it up later by its id".into(),
                    job_id: Some(up.id.clone()),
                });
            }
            tokio::time::sleep(self.0.poll_interval()).await;
            up = self.get(&up.id).await?;
        }
        match (up.state.as_str(), up.record_id) {
            ("filed", Some(record_id)) => Ok(Receipt {
                record_id,
                sha256: whole,
                size: Some(size),
                ..Receipt::default()
            }),
            _ => Err(Error::invalid(up.error.unwrap_or_else(|| {
                "the upload wasn't filed; please try again".into()
            }))),
        }
    }

    async fn send_parts(&self, id: &str, path: &Path, up: &Upload) -> Result<(Vec<Value>, String)> {
        let mut f = tokio::fs::File::open(path).await?;
        let mut whole = Sha256::new();
        let mut done = Vec::new();
        let part_size = up.part_size.max(1);
        for number in 1..=up.part_count.max(1) {
            let offset = (u64::from(number) - 1) * part_size;
            let len = part_size.min(up.size.saturating_sub(offset));
            f.seek(std::io::SeekFrom::Start(offset)).await?;
            let mut data = vec![0u8; usize::try_from(len).unwrap_or(usize::MAX)];
            f.read_exact(&mut data).await?;
            whole.update(&data);
            let sha = b64(&Sha256::digest(&data));
            let signed = self
                .0
                .json(
                    Request::post(format!("/folio/uploads/{id}/parts")).json(json!({
                        "parts": [{ "number": number, "size": len, "sha256": sha }]
                    })),
                )
                .await?;
            let part = signed
                .get("parts")
                .and_then(|p| p.get(0))
                .ok_or_else(|| Error::Decode("the upload link was missing".into()))?;
            let url = part.get("url").and_then(Value::as_str).unwrap_or_default();
            let headers: Vec<(String, String)> = part
                .get("headers")
                .and_then(Value::as_object)
                .map(|h| {
                    h.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            self.0.put_signed(url, &headers, data).await?;
            done.push(json!({ "number": number, "sha256": sha }));
        }
        Ok((done, hex(&whole.finalize())))
    }

    pub async fn get(&self, upload_id: &str) -> Result<Upload> {
        let r = Request::get(format!("/folio/uploads/{}", seg(upload_id, "upload id")?));
        decode(self.0.json(r).await?)
    }

    /// Your open large uploads.
    pub async fn list(&self) -> Result<Vec<Upload>> {
        list(&self.0.json(Request::get("/folio/uploads")).await?, "items")
    }

    pub async fn stop(&self, upload_id: &str) -> Result<Upload> {
        let r = Request::new(
            Method::DELETE,
            format!("/folio/uploads/{}", seg(upload_id, "upload id")?),
        );
        decode(self.0.json(r).await?)
    }
}

/// Exports, built in the background and downloaded as a zip.
#[derive(Debug, Clone, Copy)]
pub struct Exports<'a>(&'a Transport);

impl Exports<'_> {
    pub async fn create(&self, o: ExportOptions, reason: Option<AccessReason>) -> Result<Export> {
        let mut body = Map::new();
        body.insert("kind".into(), json!(o.kind));
        if !o.records.is_empty() {
            body.insert("records".into(), json!(o.records));
        }
        if let Some(f) = o.folder {
            body.insert("folder".into(), json!(f));
            body.insert("recursive".into(), json!(o.recursive));
        }
        if let Some(m) = o.matter {
            body.insert("matter".into(), json!(m));
        }
        if let Some(s) = o.subject {
            body.insert("subject".into(), json!(s));
        }
        let mut r = Request::post("/folio/exports").json(Value::Object(body));
        if let Some(reason) = reason {
            r = reason.apply(r)?;
        }
        decode(self.0.json(r).await?)
    }

    pub async fn get(&self, export_id: &str) -> Result<Export> {
        let r = Request::get(format!("/folio/exports/{}", seg(export_id, "export id")?));
        decode(self.0.json(r).await?)
    }

    /// Wait until the export is ready (or has failed).
    pub async fn wait(&self, export_id: &str, timeout: Option<Duration>) -> Result<Export> {
        let deadline = Instant::now() + timeout.unwrap_or(Duration::from_secs(600));
        loop {
            let e = self.get(export_id).await?;
            if !matches!(e.state.as_str(), "queued" | "running") {
                return Ok(e);
            }
            if Instant::now() >= deadline {
                return Err(Error::CheckTimeout {
                    message: "the export is still being built; look it up later by its id".into(),
                    job_id: Some(e.id),
                });
            }
            tokio::time::sleep(self.0.poll_interval()).await;
        }
    }

    pub async fn download(&self, export_id: &str) -> Result<Vec<u8>> {
        let r = Request::get(format!(
            "/folio/exports/{}/download",
            seg(export_id, "export id")?
        ))
        .accept("application/zip");
        self.0.bytes(r).await
    }
}

/// Pins that keep records or folders out of colder storage.
#[derive(Debug, Clone, Copy)]
pub struct Pins<'a>(&'a Transport);

impl Pins<'_> {
    /// Pin a `record` or a `folder` (`kind`) by its id or path.
    pub async fn pin(&self, kind: &str, value: &str, why: Why) -> Result<Pin> {
        let mut body = why.fields()?;
        body.insert("kind".into(), json!(kind));
        body.insert("value".into(), json!(value));
        decode(
            self.0
                .json(Request::post("/folio/pins").json(Value::Object(body)))
                .await?,
        )
    }

    pub async fn list(&self, include_ended: bool) -> Result<Vec<Pin>> {
        let r = Request::get("/folio/pins").opt("include_ended", include_ended.then_some(true));
        list(&self.0.json(r).await?, "pins")
    }

    pub async fn end(&self, pin_id: &str, why: Why) -> Result<Pin> {
        let r = Request::post(format!("/folio/pins/{}/end", seg(pin_id, "pin id")?))
            .json(Value::Object(why.fields()?));
        decode(self.0.json(r).await?)
    }
}

/// Imports from another system: a list of lines first, then each line's file.
#[derive(Debug, Clone, Copy)]
pub struct Imports<'a>(&'a Transport);

impl Imports<'_> {
    /// Start an import, or add lines to the one with this reference. Each line is an object
    /// with at least `reference`, `folder` and `name`, as in the API reference.
    pub async fn add(
        &self,
        reference: &str,
        source_system: &str,
        items: Vec<Value>,
    ) -> Result<Value> {
        let r = Request::post("/folio/imports").json(json!({
            "reference": reference,
            "source_system": source_system,
            "items": items,
        }));
        self.0.json(r).await
    }

    /// The same from a CSV file of lines.
    pub async fn add_csv(
        &self,
        reference: &str,
        source_system: &str,
        csv: Vec<u8>,
    ) -> Result<Value> {
        let r = Request::post("/folio/imports")
            .param("reference", reference)
            .param("source_system", source_system)
            .raw("text/csv".into(), csv);
        self.0.json(r).await
    }

    pub async fn list(&self) -> Result<Value> {
        self.0.json(Request::get("/folio/imports")).await
    }

    pub async fn get(&self, import_id: &str) -> Result<Value> {
        self.0.json(Request::get(import_path(import_id, "")?)).await
    }

    /// Send the file for the line with this reference.
    pub async fn send(&self, import_id: &str, line: &str, data: Vec<u8>) -> Result<Value> {
        let r = Request::post(import_path(import_id, "/content")?)
            .param("reference", line)
            .raw("application/octet-stream".into(), data);
        self.0.json(r).await
    }

    /// The lines, optionally in one `state`.
    pub async fn items(
        &self,
        import_id: &str,
        state: Option<&str>,
        after: Option<u64>,
        limit: Option<u32>,
    ) -> Result<Value> {
        let r = Request::get(import_path(import_id, "/items")?)
            .opt("state", state)
            .opt("after", after)
            .opt("limit", limit);
        self.0.json(r).await
    }

    /// Close it: no more lines are taken.
    pub async fn close(&self, import_id: &str) -> Result<Value> {
        self.0
            .json(Request::post(import_path(import_id, "/close")?))
            .await
    }

    pub async fn report(&self, import_id: &str) -> Result<Value> {
        self.0
            .json(Request::get(import_path(import_id, "/report")?))
            .await
    }

    /// Every line's hash, as CSV.
    pub async fn manifest_csv(&self, import_id: &str) -> Result<Vec<u8>> {
        self.0
            .bytes(Request::get(import_path(import_id, "/manifest.csv")?).accept("text/csv"))
            .await
    }
}

fn import_path(import_id: &str, rest: &str) -> Result<String> {
    Ok(format!(
        "/folio/imports/{}{rest}",
        seg(import_id, "import id")?
    ))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn b64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::b64;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
    }
}
