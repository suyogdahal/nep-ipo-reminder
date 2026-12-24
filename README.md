# Nep IPO Reminder

A tiny Rust system that keeps an eye on open IPO/FPO/Right Share listings in Nepal
and nudges subscribers before they miss another one.

> Subscribe [here](https://bit.ly/46bZqHB) if you want nudges too.  
> Free tier limit: 300 emails/day — might miss some, sorry :)

## How it works

1. Queries ShareSansar's `existing-issues` DataTables endpoint directly (no headless browser needed), paginating 20 rows at a time and keeping `Status = Open` for IPO, FPO, and Right Share.
2. Fetches subscriber emails from a Brevo contact list.
3. Sends each subscriber a plain-text + HTML "Final Day" email with a `text/calendar` invite (`METHOD:REQUEST`) for 9:00–10:00 AM NPT on the closing date, via Brevo's SMTP relay (STARTTLS).
4. Records HMAC-SHA256 hashes of `email|symbol|opening_date` in `data/sent_ledger.json` to avoid duplicate sends; entries older than 90 days are pruned.
5. GitHub Actions runs it daily at 10:15 NPT (`30 4 * * *`) and commits ledger updates back to the repo.

## Local usage

Set the required env vars (or put them in `.env`):

- `BREVO_API_KEY`
- `BREVO_LIST_ID`
- `BREVO_SMTP_USER`
- `BREVO_SMTP_PASS`
- `DEDUPE_SALT`

Optional: `BREVO_SMTP_HOST` (default `smtp-relay.brevo.com`), `BREVO_SMTP_PORT` (default `587`), `BREVO_SENDER_EMAIL`, `BREVO_SENDER_NAME`.

```sh
cargo test
cargo run -- --verbose --dev      # send only to the dev email, bypass dedupe
cargo run -- --verbose            # full pipeline
cargo run -- --scrape-only --all-types --out open_issues.json --verbose
```

Flags: `--verbose`, `--dev`, `--force-send`, `--dump-ics`, `--scrape-only`, `--all-types`, `--type <id>`, `--out <path>`.
