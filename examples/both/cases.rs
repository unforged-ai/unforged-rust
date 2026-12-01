//! A fraud case from start to decision, the same code online and offline (`UNFORGED_MODE`).
//! Offline, start the local API first with `unforged-loupe serve`.
//!
//! `cargo run --example cases -- statement.pdf payslip.pdf new-statement.pdf`
use unforged::loupe::{Case, LoupeOptions, NewCase, Outcome, Replaces};
use unforged::Unforged;

/// Opens a case, checks the first documents, adds the applicant's new statement as round 2 in
/// place of the first one, and records the decision.
pub async fn run(
    client: &Unforged,
    statement: &str,
    payslip: &str,
    new_statement: &str,
) -> unforged::Result<Case> {
    let cases = client.loupe().cases();
    let case = cases
        .open(NewCase::new("Sam Lee", "mortgages").reference("APP-1042"))
        .await?;
    println!("opened {}", case.id);

    let first = cases
        .add_round(&case.id, [statement, payslip], &[], LoupeOptions::default())
        .await?;
    println!("round 1 is check {}", first.id);

    // The new statement takes the place of round 1's first document, so the two are compared.
    let second = cases
        .add_round(
            &case.id,
            [new_statement],
            &[Some(Replaces::new(1, 0))],
            LoupeOptions::default(),
        )
        .await?;
    println!("round 2 is check {}", second.id);

    let decided = cases
        .review(
            &case.id,
            Outcome::Genuine,
            "The new statement matches the bank's own copy",
        )
        .await?;
    println!("{}: {}", decided.id, decided.status);
    Ok(decided)
}

#[tokio::main]
async fn main() -> unforged::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [statement, payslip, new_statement] = args.as_slice() else {
        eprintln!("usage: cases <statement> <payslip> <new statement>");
        std::process::exit(2);
    };
    let client = Unforged::from_env()?;
    run(&client, statement, payslip, new_statement).await?;
    Ok(())
}
