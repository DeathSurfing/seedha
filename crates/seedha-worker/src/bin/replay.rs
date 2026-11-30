use std::path::Path;
use std::process::ExitCode;

use seedha_adapters::telephony::trace::Trace;
use seedha_worker::replay::replay;

#[tokio::main]
async fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: replay <trace.jsonl> [speed, default 1000]");
        return ExitCode::from(2);
    };

    let speed = match std::env::args().nth(2) {
        Some(value) => match value.parse::<f64>() {
            Ok(speed) if speed.is_finite() && speed > 0.0 => speed,
            _ => {
                eprintln!("speed must be a positive number");
                return ExitCode::from(2);
            }
        },
        None => 1000.0,
    };

    let jsonl = match std::fs::read_to_string(&path) {
        Ok(jsonl) => jsonl,
        Err(error) => {
            eprintln!("cannot read {path}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let name = Path::new(&path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("trace");

    let trace = match Trace::parse(name, &jsonl) {
        Ok(trace) => trace,
        Err(error) => {
            eprintln!("cannot parse {path}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let report = replay(trace, speed).await;
    println!("{}", report.format());

    ExitCode::SUCCESS
}
