use chrono::NaiveDate;
use sandstorm_stats::{
    app,
    db::{validate_range, Database},
};

enum Command {
    Serve,
    Prune,
    Check {
        from: NaiveDate,
        to: NaiveDate,
        rebuild: bool,
    },
}
fn command(args: &[String]) -> Result<Command, Box<dyn std::error::Error>> {
    match args {
        [] => Ok(Command::Serve),
        [name] if name == "prune" => Ok(Command::Prune),
        [name, from, to] if name == "check" || name == "rebuild" => {
            let from = from.parse()?;
            let to = to.parse()?;
            validate_range("daily", from, to)?;
            Ok(Command::Check {
                from,
                to,
                rebuild: name == "rebuild",
            })
        }
        _ => Err("usage: sandstorm-stats [prune | check FROM TO | rebuild FROM TO]".into()),
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let command = command(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let db_path = std::env::var("STATS_DB").unwrap_or_else(|_| "/var/stats.sqlite3".into());
    let mut db = Database::open(&db_path)?;
    match command {
        Command::Serve => {
            // Sandstorm's HTTP bridge is the only trusted ingress.
            let listener = tokio::net::TcpListener::bind("127.0.0.1:8000").await?;
            axum::serve(listener, app(db, "/opt/app/web")).await?;
        }
        Command::Prune => println!(
            "{}",
            serde_json::json!({"deleted":db.prune_raw(chrono::Utc::now())?})
        ),
        Command::Check { from, to, rebuild } => {
            let result = db.reconcile(from, to, rebuild)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            if !rebuild && !result.matches {
                return Err("aggregate differences found".into());
            }
        }
    }
    Ok(())
}
