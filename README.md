# Unforged for Rust

Check signatures with Nib and documents with Loupe, keep records in Folio, and send documents for
signing with Sig. Nib and Loupe also run offline on your own servers, and the same code works in
both modes.

```toml
[dependencies]
unforged = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Rust 1.89 or later. The client is async; the `blocking` feature gives one for code without a
runtime.

## Nib: check a signature

```rust
use unforged::nib::VerifyOptions;
use unforged::Unforged;

#[tokio::main]
async fn main() -> unforged::Result<()> {
    let client = Unforged::new("unf_...")?;
    client.nib().enrol("cust-88", ["signature-card.png"], "signature_card").await?;

    let result = client.nib().verify("application.pdf", VerifyOptions::subject("cust-88")).await?;
    println!("{:?} {:?}", result.decision, result.best_match().and_then(|m| m.match_probability));
    Ok(())
}
```

`VerifyOptions::references(["card.png"])` compares with files instead of an enrolled person, and
`.target(Target::named_box("applicant_signature"))` checks one place on a form. A file can be a
path, `File::named("a.pdf", bytes)` or `File::url("https://...")`.

## Loupe: check a statement or payslip

```rust
use unforged::loupe::{Declared, LoupeOptions};

let options = LoupeOptions::default()
    .applicant("APP-1042")
    .declared(Declared { yearly_income: Some(4_200_000), ..Declared::default() });
let report = client.loupe().check(["statement.pdf", "payslip.pdf"], options).await?;
println!("{:?} {:?}", report.result.verdict, report.result.top_reasons);
```

Amounts are in pence. `loupe().checks()` covers the review queue, `loupe().cases()` follows one
applicant over several rounds of documents, `loupe().requests()` emails them an upload link, and
`loupe().network()` shows matches with other members' checks.

## Offline

```rust
use unforged::{Mode, Unforged};

let client = Unforged::builder().mode(Mode::Offline).build()?; // licence from UNFORGED_LICENSE
client.nib().verify("application.pdf", VerifyOptions::references(["card.png", "passport.pdf"])).await?;
client.loupe().check(["statement.pdf"], LoupeOptions::default()).await?;
```

The SDK runs `unforged-nib` and `unforged-loupe` from your `PATH`, or from `.nib_binary(...)` and
`.loupe_binary(...)`. Offline it never stores reference signatures: you pass them with each check,
or give `.reference_source(...)` (a function, a map, or a folder such as
`"/secure/refs/{subject}"`) so `VerifyOptions::subject("cust-88")` works as it does online. Loupe's
queue and cases go to `unforged-loupe serve`, at `UNFORGED_LOCAL_URL`.

| Variable | Online | Offline |
|---|---|---|
| `UNFORGED_MODE` | `hosted` (default) | `offline` |
| `UNFORGED_API_KEY` | your API key | a local key, if your local API asks for one |
| `UNFORGED_LICENSE` or `UNFORGED_LICENSE_FILE` | | the licence, or the path to it |
| `UNFORGED_NIB_BINARY`, `UNFORGED_LOUPE_BINARY` | | where the binaries are |
| `UNFORGED_LOCAL_URL` | | your local API |

`Unforged::from_env()` reads them. A call that only works in one mode returns
`Error::NotSupported` and says what to use instead.

## Folio: keep records

```rust
use unforged::folio::{AccessReason, DownloadOptions, FilingOptions};

let folio = client.folio()?;
let receipt = folio.records().file("agreement.pdf", FilingOptions::folder("loans/2026")).await?;
let pdf = folio.records().download(&receipt.record_id, DownloadOptions::reason(AccessReason::code("audit"))).await?;
folio.uploads().file("scan-archive.zip", FilingOptions::folder("loans/2026"), None).await?; // over 50 MB
```

Folio also covers search, legal holds, retention, the ledger, erasure, exports and reasons for
opening records. A change that needs a second person comes back as `Change::Pending`.

## Sig: send for signing

```rust
use unforged::sig::{PackageOptions, Signer};

let package = client
    .sig()?
    .create_package(vec!["loan.pdf".into()], &[Signer::new("Ada Lovelace", "ada@example.com")], PackageOptions::default())
    .await?;
```

## Licences for your clients

```rust
use unforged::licensing::{Include, NewLicence};

let licence = client.licensing().give(NewLicence::new("Leeds branch").days(14).includes([Include::Nib])).await?;
```

This works online, and offline through your own `unforged-licence-server`.

## Errors and webhooks

Every call returns `unforged::Result`. `err.is_not_found()`, `Error::CheckFailed`,
`Error::Licence` and `Error::CheckTimeout` are the ones you'll handle most. Busy and rate-limited
requests are retried with the same idempotency key, so a document is never checked twice.

```rust
let event = unforged::webhooks::construct_event(&raw_body, signature_header, &secret)?;
```

## Examples

Each one says at the top how to run it: `cargo run --example <name> -- ...`.

| Online | |
|---|---|
| [`quickstart`](examples/online/quickstart.rs) | Check a signature through the API |
| [`loupe`](examples/online/loupe.rs) | Check documents with Loupe, online or offline |
| [`money_story`](examples/online/money_story.rs) | A check's money story and summary, month by month |
| [`upload_link`](examples/online/upload_link.rs) | Send an applicant a link to add their documents |
| [`webhook`](examples/online/webhook.rs) | Check a webhook's signature |
| [`blocking`](examples/online/blocking.rs) | The same without an async runtime |

| Offline | |
|---|---|
| [`offline`](examples/offline/offline.rs) | Check a signature on this machine |
| [`offline_reference_formats`](examples/offline/offline_reference_formats.rs) | References in whatever form you keep them |
| [`offline_reference_sources`](examples/offline/offline_reference_sources.rs) | Check by subject with a folder, your own lookup or a map |
| [`offline_signature_or_document`](examples/offline/offline_signature_or_document.rs) | A signature crop, a whole document, one region, a photo of a page |
| [`offline_forms`](examples/offline/offline_forms.rs) | Form templates and named boxes |
| [`offline_extract_then_verify`](examples/offline/offline_extract_then_verify.rs) | Cut out every signature, then check each |
| [`give_licence`](examples/offline/give_licence.rs) | A short-lived licence for a client, online or from your licence server |

| Either | |
|---|---|
| [`same_code_both_modes`](examples/both/same_code_both_modes.rs) | One function, online or offline by `UNFORGED_MODE` |
| [`cases`](examples/both/cases.rs) | A fraud case from start to decision |

## Development

```bash
just check   # fmt, clippy, tests and cargo deny, as CI runs them
just hooks   # the pre-push hook
```

`just test-real <pack> <licence> <test kit files>` runs the tests against the real binaries, and
`just conformance <suite folder>` plays the shared conformance scenarios.

## Licence

MIT (see `LICENSE`). The offline binaries come with your Unforged licence.
