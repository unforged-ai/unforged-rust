# Changelog

What changes for you in each version. The version numbers follow semver: before 1.0, a minor
version (0.2 to 0.3) can change a call, and a patch version never does.

## Unreleased

- Loupe: `Declared` takes everything the applicant told you, in pence: how they earn, first-time
  buyer, employer and start date, the deposit and where it comes from, monthly commitments,
  turnover, a landlord's properties and a joint applicant. `yearly_income` is in pence too, as the
  API has always taken it; code that passed pounds needs to multiply by 100.
- Loupe: upload links take `declared`, `ask_giver` asks the person giving part of a deposit for
  their own documents, `ask` answers a question about a check's sums, and `personal_data`
  downloads what a check holds about the applicant or the giver.
- Loupe: `network()` for the fraud network: settings, matches, challenges, conversations, shared
  pages and alerts.
- Folio: `uploads().file(..)` files documents over 50 MB in parts. Also exports, download links,
  restores, pins, imports, folder details, protection and renames, regulator grants, usage,
  storage profiles, residency and the published head key.
- Sig: copy a package, save and send a draft, the package counts, and where signers go when
  they've finished.
- Nib: the specimen page and document signature images of a signer match.
- Licences: your developer licence, and links to a whole release pack for one platform.

## 0.1.0

The first release on crates.io.

- Nib: check signatures against a person or against reference files, online or offline, in
  batches online, with your saved policies, templates and webhooks.
- Loupe: check documents, open cases and ask applicants for more, read the money story and
  summaries, and record your team's decisions. Cases work offline through `unforged-loupe serve`.
- Sig: create, send, remind, correct and void signing packages, and download the signed copies
  and certificate.
- Folio: file, find, download and hold records, extend retention and approve changes.
- Licences: give your clients short-lived licences from the API or your own licence server.
- Webhooks: check a delivery's signature and read Loupe's events as types.
