//! The money story (UNF-1119): for each applicant, what the documents say about their income,
//! job, deposit and outgoings, every figure with the lines it came from.
use serde::Deserialize;
use serde_json::{Map, Value};

/// A figure in the story, in pence, with the lines it was built from.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Figure {
    /// What it is, as the review screen shows it, such as "Salary paid in, a year".
    pub label: String,
    pub pence: i64,
    /// What the applicant said, rather than something Loupe found.
    pub declared: bool,
    /// Where it is: `document`, `page`, `bbox` and the line as printed.
    pub lines: Vec<Value>,
    /// The findings it rests on, by code.
    pub findings: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Something the person deciding should know that isn't a finding, such as a bonus month.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StoryNote {
    pub code: String,
    pub text: String,
    pub lines: Vec<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The type of applicant, declared or suggested from the documents.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ApplicantKind {
    /// `salaried`, `variable`, `contractor`, `sole_trader`, `director`, `retired`, `benefits`
    /// or `landlord`.
    pub kind: String,
    /// Suggested from the documents; the applicant didn't say.
    pub suggested: bool,
    pub first_time_buyer: bool,
    pub joint: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One month of pay: the payslip's net beside what was paid in.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PayMonth {
    /// `YYYY-MM`
    pub month: String,
    pub payslip: Option<Figure>,
    pub paid_in: Option<Figure>,
    /// Bonus, overtime or commission that month.
    pub variable: Option<Figure>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One source of income the statements support.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct IncomeSource {
    /// `salary`, `pension`, `benefits`, `rent`, `own_transfer`, `person`, `cash`, `refund`,
    /// `dividend` or `other`.
    pub source: String,
    pub payer: Option<String>,
    pub yearly: Figure,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Income: declared, on the payslips, and what the statements support.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Income {
    pub declared: Option<Figure>,
    /// The payslips' yearly gross.
    pub payslips: Option<Figure>,
    /// What the statements support, a year; absent when they cover under three months.
    pub supported: Option<Figure>,
    pub by_source: Vec<IncomeSource>,
    pub covers_months: u32,
    pub months: Vec<PayMonth>,
    pub notes: Vec<StoryNote>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How long they've been in the job.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Job {
    pub employer: Option<String>,
    /// `YYYY-MM-DD`, as the applicant declared it.
    pub declared_start: Option<String>,
    /// `YYYY-MM-DD`, the earliest start the documents support.
    pub earliest_start: Option<String>,
    pub earliest_lines: Vec<Value>,
    pub months_this_tax_year: Option<u32>,
    pub notes: Vec<StoryNote>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One part of the deposit.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DepositPart {
    /// `saved`, `person`, `own_account`, `organisation`, `cash` or `unknown`.
    pub kind: String,
    pub figure: Figure,
    pub payer: Option<String>,
    /// `YYYY-MM-DD`
    pub on: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Where the deposit came from.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Deposit {
    pub declared: Option<Figure>,
    pub total: Figure,
    pub parts: Vec<DepositPart>,
    /// `YYYY-MM-DD`, how far back the statements let Loupe trace it.
    pub traced_back_to: Option<String>,
    /// The deposit in a sentence, such as how much could be traced.
    pub sentence: String,
    pub notes: Vec<StoryNote>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// What goes out each month.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Commitments {
    pub declared: Option<Figure>,
    pub monthly_in: Option<Figure>,
    pub monthly_out: Option<Figure>,
    pub spending_monthly: Option<Figure>,
    pub essentials_monthly: Option<Figure>,
    pub seen: Vec<Figure>,
    pub notes: Vec<StoryNote>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Something the documents couldn't confirm, with the question to ask.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Unconfirmed {
    pub text: String,
    pub question: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One applicant's money story.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MoneyStory {
    /// Their name as the documents give it, when known.
    pub applicant: Option<String>,
    pub kind: Option<ApplicantKind>,
    /// The story in one or two sentences.
    pub headline: String,
    pub income: Option<Income>,
    pub job: Option<Job>,
    pub deposit: Option<Deposit>,
    pub commitments: Option<Commitments>,
    pub unconfirmed: Vec<Unconfirmed>,
    pub notes: Vec<StoryNote>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl MoneyStory {
    /// Each month of pay as a row, ready for a spreadsheet or a data frame.
    pub fn monthly_table(&self) -> Vec<PayRow> {
        self.income
            .as_ref()
            .map(|i| {
                i.months
                    .iter()
                    .map(|m| PayRow {
                        month: m.month.clone(),
                        payslip_pence: m.payslip.as_ref().map(|f| f.pence),
                        paid_in_pence: m.paid_in.as_ref().map(|f| f.pence),
                        variable_pence: m.variable.as_ref().map(|f| f.pence),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// One month of pay in the money story's monthly table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayRow {
    /// `YYYY-MM`
    pub month: String,
    /// The payslip's net pay.
    pub payslip_pence: Option<i64>,
    /// What was paid into the account.
    pub paid_in_pence: Option<i64>,
    /// Bonus, overtime or commission.
    pub variable_pence: Option<i64>,
}

/// Reads each story, skipping any that can't be read rather than failing the whole result.
pub(crate) fn stories(v: &Value) -> Vec<MoneyStory> {
    crate::json::arr(v, "money_story")
        .iter()
        .filter_map(|s| crate::model::decode(s.clone()).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stories_read_their_figures_and_keep_what_they_dont_know() {
        let v = json!({"money_story": [{
            "applicant": "Sam Lee", "headline": "Salary matches the payslips.",
            "kind": {"kind": "salaried"},
            "income": {"covers_months": 3, "supported": {"label": "Salary", "pence": 3_600_000},
                "months": [{"month": "2026-09", "payslip": {"label": "Net", "pence": 250_000},
                    "paid_in": {"label": "Paid in", "pence": 250_000}}]},
            "future_section": {"x": 1}
        }]});
        let s = &stories(&v)[0];
        assert_eq!(s.applicant.as_deref(), Some("Sam Lee"));
        assert_eq!(
            s.income.as_ref().unwrap().supported.as_ref().unwrap().pence,
            3_600_000
        );
        let row = &s.monthly_table()[0];
        assert_eq!(row.month, "2026-09");
        assert_eq!(row.paid_in_pence, Some(250_000));
        assert_eq!(row.variable_pence, None);
        assert_eq!(s.extra["future_section"]["x"], 1);
    }
}
