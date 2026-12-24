mod brevo;
mod config;
mod email;
mod ics;
mod ledger;
mod scraper;

use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use chrono::Utc;
use clap::Parser;
use lettre::AsyncTransport;

use config::{Config, DEFAULT_TYPE_IDS, DEV_EMAIL};
use scraper::{IssueRow, TYPE_CONFIG};

#[derive(Debug, Parser)]
#[command(name = "nep-ipo-reminder", about = "Email reminders for open IPO/FPO/Right Share issues in Nepal")]
struct Cli {
    /// Enable verbose logging
    #[arg(long)]
    verbose: bool,

    /// Send even if already recorded in the ledger (for testing)
    #[arg(long)]
    force_send: bool,

    /// Dev mode: send only to a single test email and bypass dedupe
    #[arg(long)]
    dev: bool,

    /// Write the last generated ICS to data/last_invite.ics
    #[arg(long)]
    dump_ics: bool,

    /// Only scrape open issues to a JSON file and exit
    #[arg(long)]
    scrape_only: bool,

    /// With --scrape-only, fetch all supported issue types
    #[arg(long)]
    all_types: bool,

    /// With --scrape-only, issue type to fetch (default: 1 = IPO)
    #[arg(long, alias = "type", default_value_t = 1)]
    issue_type: i32,

    /// With --scrape-only, output JSON file path
    #[arg(long, default_value = "./open_issues.json")]
    out: String,
}

fn log(message: &str, verbose: bool) {
    if verbose {
        println!("{message}");
    }
}

async fn run_scrape_only(cli: &Cli) -> Result<()> {
    let type_ids: Vec<i32> = if cli.all_types {
        TYPE_CONFIG.iter().map(|(id, _)| *id).collect()
    } else {
        vec![cli.issue_type]
    };
    let rows = scraper::fetch_all_open_issues(&type_ids, cli.verbose).await?;
    let out = Path::new(&cli.out);
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(out, serde_json::to_string_pretty(&rows)?)?;
    log(&format!("Found {} open rows.", rows.len()), cli.verbose);
    log(&format!("Wrote {}.", out.display()), cli.verbose);
    Ok(())
}

fn maybe_dump_ics(ics: &str, dump_ics: bool) -> Result<()> {
    if dump_ics {
        let dir = Path::new("data");
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join("last_invite.ics"), ics)?;
    }
    Ok(())
}

fn should_send(row: &IssueRow) -> bool {
    !row.symbol.trim().is_empty()
        && !row.opening_date.trim().is_empty()
        && !row.closing_date.trim().is_empty()
}

async fn run_pipeline(cli: &Cli, cfg: &Config) -> Result<()> {
    let open_rows = scraper::fetch_all_open_issues(DEFAULT_TYPE_IDS, cli.verbose).await?;
    log(&format!("Open rows: {}", open_rows.len()), cli.verbose);
    if open_rows.is_empty() {
        return Ok(());
    }

    let emails = if cli.dev {
        log(&format!("Dev mode enabled: sending only to {DEV_EMAIL}"), cli.verbose);
        vec![DEV_EMAIL.to_string()]
    } else {
        let contacts = brevo::fetch_contacts(&cfg.brevo_api_key, &cfg.brevo_list_id, cli.verbose)
            .await?;
        log(&format!("Contacts fetched: {}", contacts.len()), cli.verbose);
        log(&format!("Recipients: {}", contacts.len()), cli.verbose);
        contacts
    };

    let mut ledger = if cli.dev {
        ledger::Ledger::new()
    } else {
        let mut loaded = ledger::load_ledger(ledger::default_ledger_path())?;
        ledger::prune_ledger(&mut loaded, 90, Utc::now());
        loaded
    };

    let transport = email::smtp_transport(
        &cfg.smtp_host,
        cfg.smtp_port,
        &cfg.smtp_user,
        &cfg.smtp_pass,
    )?;

    let mut sent_count = 0usize;
    let mut failed_count = 0usize;
    let now = Utc::now().to_rfc3339();

    for row in &open_rows {
        let issue_id = match ledger::issue_id_from_row(row) {
            Ok(id) => id,
            Err(err) => {
                log(&format!("Skipping row: {err}"), cli.verbose);
                continue;
            }
        };
        if !should_send(row) {
            log(
                &format!("Skipping {issue_id}: missing Closing Date"),
                cli.verbose,
            );
            continue;
        }
        if let Err(err) = ics::parse_closing_date(&row.closing_date) {
            log(&format!("Skipping {issue_id}: {err}"), cli.verbose);
            continue;
        }

        let subject = email::subject_for(row);
        let body = email::body_for(row);
        let html = email::html_for(row);

        for recipient in &emails {
            let ics = match ics::build_ics(
                row,
                &issue_id,
                recipient,
                &cfg.sender_email,
                &cfg.sender_name,
            ) {
                Ok(ics) => ics,
                Err(err) => {
                    failed_count += 1;
                    eprintln!("Failed to build ICS for {recipient} for {issue_id}: {err}");
                    continue;
                }
            };
            if let Err(err) = maybe_dump_ics(&ics, cli.dump_ics) {
                eprintln!("Failed to dump ICS for {issue_id}: {err}");
            }

            let key = ledger::dedupe_key(&cfg.dedupe_salt, recipient, &issue_id);
            if !(cli.dev || cli.force_send)
                && ledger
                    .get(&issue_id)
                    .is_some_and(|bucket| bucket.contains_key(&key))
            {
                continue;
            }

            let message = match email::build_message(
                &cfg.sender_email,
                &cfg.sender_name,
                recipient,
                &subject,
                &body,
                &html,
                &ics,
            ) {
                Ok(msg) => msg,
                Err(err) => {
                    failed_count += 1;
                    eprintln!("Failed to build message for {recipient} for {issue_id}: {err}");
                    continue;
                }
            };
            match transport.send(message).await {
                Ok(_) => {
                    if !cli.dev {
                        ledger
                            .entry(issue_id.clone())
                            .or_default()
                            .insert(key, now.clone());
                    }
                    sent_count += 1;
                }
                Err(err) => {
                    failed_count += 1;
                    eprintln!("Failed to send to {recipient} for {issue_id}: {err}");
                }
            }
        }
    }

    if sent_count > 0 && !cli.dev {
        ledger::save_ledger(ledger::default_ledger_path(), &ledger)?;
    }

    log(&format!("Sent {sent_count} emails."), cli.verbose);
    if failed_count > 0 {
        anyhow::bail!("{failed_count} email(s) failed.");
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    dotenvy::dotenv().ok();
    let cli = Cli::parse();

    let result = if cli.scrape_only {
        run_scrape_only(&cli).await
    } else {
        match Config::from_env() {
            Ok(cfg) => run_pipeline(&cli, &cfg).await,
            Err(missing) => {
                eprintln!("Missing env vars: {}", missing.join(", "));
                return ExitCode::from(2);
            }
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
