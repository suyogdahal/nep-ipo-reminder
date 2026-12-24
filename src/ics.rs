use anyhow::{Context, Result};
use chrono::{FixedOffset, NaiveDate, TimeZone, Utc};
use sha2::{Digest, Sha256};

use crate::scraper::IssueRow;

const NEPAL_OFFSET_SECS: i32 = 5 * 3600 + 45 * 60;
const FOLD_LIMIT: usize = 70;

/// Escape special characters per RFC 5545 TEXT values.
pub fn ics_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace('\n', "\\n")
}

/// Fold long content lines to at most `limit` UTF-8 octets per line,
/// using CRLF + single space continuation per RFC 5545.
pub fn fold_ics(ics: &str, limit: usize) -> String {
    let mut folded = Vec::new();
    for line in ics.split("\r\n") {
        if line.len() <= limit {
            folded.push(line.to_string());
            continue;
        }
        let mut rest = line;
        let mut is_first = true;
        while !rest.is_empty() {
            let max_bytes = if is_first {
                limit
            } else {
                limit.saturating_sub(1)
            }
            .max(1);
            let mut split_at = 0;
            for (idx, ch) in rest.char_indices() {
                let next = idx + ch.len_utf8();
                if next > max_bytes {
                    break;
                }
                split_at = next;
            }
            if split_at == 0 {
                // Ensure forward progress if a single character exceeds max_bytes.
                split_at = rest.chars().next().map_or(0, char::len_utf8);
            }
            let (chunk, tail) = rest.split_at(split_at);
            if is_first {
                folded.push(chunk.to_string());
                is_first = false;
            } else {
                folded.push(format!(" {chunk}"));
            }
            rest = tail;
        }
    }
    folded.join("\r\n")
}

pub fn parse_closing_date(closing_date: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(closing_date, "%Y-%m-%d")
        .with_context(|| format!("Invalid Closing Date: {closing_date}"))
}

pub fn build_ics(
    row: &IssueRow,
    issue_id: &str,
    recipient: &str,
    organizer_email: &str,
    organizer_name: &str,
) -> Result<String> {
    let nepal_tz = FixedOffset::east_opt(NEPAL_OFFSET_SECS).expect("valid offset");
    let closing = parse_closing_date(&row.closing_date)?;
    let start_local = nepal_tz
        .from_local_datetime(&closing.and_hms_opt(9, 0, 0).expect("valid time"))
        .single()
        .expect("unambiguous NPT time");
    let end_local = start_local + chrono::Duration::hours(1);
    let start_utc = start_local.with_timezone(&Utc).format("%Y%m%dT%H%M%SZ");
    let end_utc = end_local.with_timezone(&Utc).format("%Y%m%dT%H%M%SZ");

    let uid = hex::encode(Sha256::digest(issue_id.as_bytes()));
    let summary = ics_escape(&format!(
        "Final Day: {} {} ({})",
        row.issue_type, row.company, row.symbol
    ));
    let description = ics_escape(&format!(
        "Final day to apply (9:00–10:00 AM NPT reminder).\\n\
         Close: {}\\n\
         Issue Manager: {}",
        row.closing_date, row.issue_manager
    ));
    let now = Utc::now().format("%Y%m%dT%H%M%SZ");

    let lines = [
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//nep-ipo-reminder//EN".to_string(),
        "CALSCALE:GREGORIAN".to_string(),
        "METHOD:REQUEST".to_string(),
        "BEGIN:VEVENT".to_string(),
        format!("UID:{uid}"),
        format!("DTSTAMP:{now}"),
        format!("ORGANIZER;CN={}:mailto:{}", ics_escape(organizer_name), organizer_email),
        format!(
            "ATTENDEE;CN={};ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{}",
            ics_escape(recipient),
            recipient
        ),
        format!("SUMMARY:{summary}"),
        format!("DESCRIPTION:{description}"),
        format!("DTSTART:{start_utc}"),
        format!("DTEND:{end_utc}"),
        "SEQUENCE:0".to_string(),
        "STATUS:CONFIRMED".to_string(),
        "TRANSP:OPAQUE".to_string(),
        "END:VEVENT".to_string(),
        "END:VCALENDAR".to_string(),
    ];
    let ics = format!("{}\r\n", lines.join("\r\n"));
    Ok(fold_ics(&ics, FOLD_LIMIT))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_row() -> IssueRow {
        IssueRow {
            symbol: "HFIL".into(),
            company: "Hotel Forest Inn Limited".into(),
            opening_date: "2026-02-05".into(),
            closing_date: "2026-02-09".into(),
            issue_manager: "NIC Asia Capital Limited".into(),
            issue_type: "IPO".into(),
            type_id: 1,
        }
    }

    #[test]
    fn build_ics_final_day_window() {
        let ics = build_ics(
            &sample_row(),
            "HFIL|2026-02-05",
            "test@example.com",
            "sender@example.com",
            "Sender",
        )
        .unwrap();
        assert!(ics.contains("SUMMARY:Final Day: IPO Hotel Forest Inn Limited (HFIL)"));
        assert!(ics.contains("DTSTART:20260209T031500Z")); // 09:00 NPT
        assert!(ics.contains("DTEND:20260209T041500Z")); // 10:00 NPT
        assert!(ics.contains("METHOD:REQUEST"));
        assert!(ics.ends_with("\r\n"));
    }

    #[test]
    fn escapes_and_folds() {
        assert_eq!(ics_escape("a\\b;c,d\ne"), "a\\\\b\\;c\\,d\\ne");
        let folded = fold_ics(&format!("{}\r\n{}", "x".repeat(80), "y".repeat(75)), 70);
        let lines: Vec<&str> = folded.split("\r\n").collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].len(), 70);
        assert_eq!(lines[1], format!(" {}", "x".repeat(10)));
        assert_eq!(lines[2].len(), 70);
        assert_eq!(lines[3], format!(" {}", "y".repeat(5)));
    }

    #[test]
    fn folds_multiple_continuations_and_utf8_boundaries() {
        let long = "a".repeat(160);
        let folded = fold_ics(&long, 70);
        let lines: Vec<&str> = folded.split("\r\n").collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].len(), 70);
        assert!(lines[1].starts_with(' '));
        assert_eq!(lines[1].len(), 70);
        assert!(lines[2].starts_with(' '));
        assert_eq!(folded.replace("\r\n ", ""), long);

        // En-dash is 3 UTF-8 bytes; must not be split across lines.
        let multibyte = format!("{}–{}", "a".repeat(68), "b".repeat(10));
        let folded_mb = fold_ics(&multibyte, 70);
        let mb_lines: Vec<&str> = folded_mb.split("\r\n").collect();
        assert!(mb_lines.iter().all(|line| line.len() <= 70));
        assert_eq!(mb_lines[0].len(), 68);
        assert!(mb_lines[1].starts_with(" –"));
        assert_eq!(folded_mb.replace("\r\n ", ""), multibyte);
    }

    #[test]
    fn build_ics_folds_long_attendee_line() {
        let recipient = "first.last.middle@somevery-long-domain.example.com";
        let ics = build_ics(
            &sample_row(),
            "HFIL|2026-02-05",
            recipient,
            "sender@example.com",
            "Sender",
        )
        .unwrap();
        assert!(ics.split("\r\n").all(|line| line.len() <= FOLD_LIMIT));
        let unfolded = ics.replace("\r\n ", "");
        assert!(unfolded.contains(&format!("ATTENDEE;CN={recipient};")));
        assert!(unfolded.contains(&format!("mailto:{recipient}")));
    }
}
