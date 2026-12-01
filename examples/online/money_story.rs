//! A check's money story and summary, month by month:
//! `UNFORGED_API_KEY=unf_... cargo run --example money_story -- chk_...`
use unforged::Unforged;

pub async fn run(client: &Unforged, check_id: &str) -> unforged::Result<usize> {
    let loupe = client.loupe();
    let check = loupe.checks()?.get(check_id).await?;
    let mut rows = 0;
    for story in check.result.iter().flat_map(|r| &r.money_story) {
        println!(
            "{}: {}",
            story.applicant.as_deref().unwrap_or("Applicant"),
            story.headline
        );
        for row in story.monthly_table() {
            println!(
                "  {}  payslip {:?}  paid in {:?}",
                row.month, row.payslip_pence, row.paid_in_pence
            );
            rows += 1;
        }
    }
    if let Some(summary) = loupe.summary(check_id).await? {
        println!("What looks wrong: {}", summary.wrong);
        for q in &summary.questions {
            println!("Ask: {q}");
        }
    }
    Ok(rows)
}

#[tokio::main]
async fn main() -> unforged::Result<()> {
    let Some(check_id) = std::env::args().nth(1) else {
        eprintln!("usage: money_story <check id>");
        std::process::exit(2);
    };
    run(&Unforged::from_env()?, &check_id).await?;
    Ok(())
}
