//! Send an applicant a link to add their documents:
//! `UNFORGED_API_KEY=unf_... cargo run --example upload_link -- "Sam Lee" sam@example.com`
use unforged::loupe::{DocumentRequest, NewRequest};
use unforged::Unforged;

pub async fn run(client: &Unforged, name: &str, email: &str) -> unforged::Result<DocumentRequest> {
    let link = client
        .loupe()
        .requests()?
        .create(
            NewRequest::to(name)
                .email(email)
                .ask("Your last three months of bank statements")
                .ask("Your last three payslips")
                .days(7),
        )
        .await?;
    println!("{}", link.url.as_deref().unwrap_or("(not sent yet)"));
    Ok(link)
}

#[tokio::main]
async fn main() -> unforged::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name, email] = args.as_slice() else {
        eprintln!("usage: upload_link <applicant name> <email>");
        std::process::exit(2);
    };
    run(&Unforged::from_env()?, name, email).await?;
    Ok(())
}
