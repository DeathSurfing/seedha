use std::env;
use std::process::ExitCode;

use seedha_adapters::store::PostgresStore;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(applied) => {
            println!("applied {applied} migrations");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("migrate failed: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<u64, Box<dyn std::error::Error>> {
    let url = env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is not set")?;
    let store = PostgresStore::connect(&url).await?;
    let applied = store.migrate().await?;
    Ok(applied)
}
