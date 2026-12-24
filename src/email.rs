use anyhow::{Context, Result};
use lettre::message::header::{ContentType, Header, HeaderName, HeaderValue};
use lettre::message::{Mailbox, Message, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::AsyncSmtpTransport;
use lettre::Tokio1Executor;

use crate::scraper::IssueRow;

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn subject_for(row: &IssueRow) -> String {
    format!(
        "Final Day: {} {} ({})",
        row.issue_type, row.company, row.symbol
    )
}

pub fn body_for(row: &IssueRow) -> String {
    format!(
        "Final day to apply for {} ({}).\n\n\
         Reminder time: 9:00–10:00 AM NPT\n\
         Type: {}\n\
         Close: {}\n\
         Issue Manager: {}\n",
        row.company, row.symbol, row.issue_type, row.closing_date, row.issue_manager
    )
}

pub fn html_for(row: &IssueRow) -> String {
    let company = escape_html(&row.company);
    let symbol = escape_html(&row.symbol);
    let issue_type = escape_html(&row.issue_type);
    let closing_date = escape_html(&row.closing_date);
    let issue_manager = escape_html(&row.issue_manager);
    format!(
        r#"<html>
  <body style="font-family: Arial, sans-serif; background:#f6f7fb; padding:24px;">
    <div style="max-width:640px;margin:0 auto;background:#ffffff;border-radius:12px;padding:24px;border:1px solid #e6e8ef;">
      <div style="font-size:14px;color:#6b7280;text-transform:uppercase;letter-spacing:.06em;margin-bottom:8px;">
        {issue_type} OPEN
      </div>
      <h1 style="font-size:22px;margin:0 0 12px 0;color:#111827;">
        {company} ({symbol})
      </h1>
      <p style="font-size:15px;color:#374151;line-height:1.5;margin:0 0 16px 0;">
        Final day to apply. Your calendar reminder is set for 9:00–10:00 AM NPT.
      </p>
      <table style="width:100%;border-collapse:collapse;font-size:14px;color:#111827;">
        <tr><td style="padding:8px 0;color:#6b7280;">Close</td><td style="padding:8px 0;">{closing_date}</td></tr>
        <tr><td style="padding:8px 0;color:#6b7280;">Reminder</td><td style="padding:8px 0;">9:00–10:00 AM NPT</td></tr>
        <tr><td style="padding:8px 0;color:#6b7280;">Issue Manager</td><td style="padding:8px 0;">{issue_manager}</td></tr>
        <tr><td style="padding:8px 0;color:#6b7280;">Type</td><td style="padding:8px 0;">{issue_type}</td></tr>
      </table>
      <p style="font-size:12px;color:#9ca3af;margin-top:16px;">
        You’re receiving this because you subscribed to IPO alerts.
      </p>
    </div>
  </body>
</html>
"#
    )
}

#[derive(Clone)]
struct ContentClass;

impl Header for ContentClass {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("Content-Class")
    }

    fn parse(_s: &str) -> std::result::Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self)
    }

    fn display(&self) -> HeaderValue {
        let name = Self::name();
        HeaderValue::new(name, "urn:content-classes:calendarmessage".to_string())
    }
}

#[derive(Clone)]
struct ForceInspectorOpen;

impl Header for ForceInspectorOpen {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("X-MS-OLK-FORCEINSPECTOROPEN")
    }

    fn parse(_s: &str) -> std::result::Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self)
    }

    fn display(&self) -> HeaderValue {
        let name = Self::name();
        HeaderValue::new(name, "TRUE".to_string())
    }
}

pub fn build_message(
    sender_email: &str,
    sender_name: &str,
    recipient: &str,
    subject: &str,
    body: &str,
    html: &str,
    ics: &str,
) -> Result<Message> {
    let from = Mailbox::new(
        Some(sender_name.to_string()),
        sender_email.parse().with_context(|| "Invalid sender email")?,
    );
    let to = Mailbox::new(
        None,
        recipient.parse().with_context(|| "Invalid recipient email")?,
    );

    let calendar_type = ContentType::parse(r#"text/calendar; charset="UTF-8"; method=REQUEST"#)
        .context("Invalid calendar content type")?;

    Ok(Message::builder()
        .from(from)
        .to(to)
        .subject(subject)
        .header(ContentClass)
        .header(ForceInspectorOpen)
        .multipart(
            MultiPart::alternative()
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_PLAIN)
                        .body(body.to_string()),
                )
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_HTML)
                        .body(html.to_string()),
                )
                .singlepart(
                    SinglePart::builder()
                        .header(calendar_type)
                        .body(ics.to_string()),
                ),
        )?)
}

pub fn smtp_transport(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let credentials = Credentials::new(user.to_string(), pass.to_string());
    Ok(
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)
            .with_context(|| "Invalid SMTP host")?
            .port(port)
            .credentials(credentials)
            .build(),
    )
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
    fn builds_multipart_calendar_message() {
        let row = sample_row();
        let ics = "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n";
        let msg = build_message(
            "sender@example.com",
            "Sender",
            "to@example.com",
            &subject_for(&row),
            &body_for(&row),
            &html_for(&row),
            ics,
        )
        .unwrap();
        let formatted_bytes = msg.formatted();
        let formatted = String::from_utf8_lossy(&formatted_bytes);
        assert!(formatted.contains("Content-Class: urn:content-classes:calendarmessage"));
        assert!(formatted.contains("X-MS-OLK-FORCEINSPECTOROPEN: TRUE"));
        assert!(formatted.contains("text/calendar"));
        assert!(formatted.contains("method=REQUEST"));
        assert!(formatted.contains("BEGIN:VCALENDAR"));
        assert!(formatted.contains("text/plain"));
        assert!(formatted.contains("text/html"));
    }
}
