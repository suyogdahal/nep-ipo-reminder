use anyhow::{Context, Result};
use reqwest::Client;
use serde::Deserialize;

const API_BASE: &str = "https://api.brevo.com/v3";
const PAGE_LIMIT: usize = 500;

#[derive(Debug, Deserialize)]
struct ContactsResponse {
    #[serde(default)]
    contacts: Vec<Contact>,
}

#[derive(Debug, Deserialize)]
struct Contact {
    email: Option<String>,
}

fn log(message: &str, verbose: bool) {
    if verbose {
        println!("{message}");
    }
}

pub async fn fetch_brevo_contacts(
    client: &Client,
    base_url: &str,
    api_key: &str,
    list_id: &str,
    verbose: bool,
) -> Result<Vec<String>> {
    let url = format!("{base_url}/contacts/lists/{list_id}/contacts");
    let mut emails = Vec::new();
    let mut offset = 0usize;

    loop {
        let resp = client
            .get(&url)
            .header("api-key", api_key)
            .header("accept", "application/json")
            .query(&[("limit", PAGE_LIMIT.to_string()), ("offset", offset.to_string())])
            .send()
            .await
            .with_context(|| "Failed to fetch Brevo contacts")?;
        if !resp.status().is_success() {
            anyhow::bail!("Brevo contacts API returned HTTP {}", resp.status());
        }
        let body: ContactsResponse = resp
            .json()
            .await
            .context("Invalid JSON from Brevo contacts API")?;
        let batch_len = body.contacts.len();
        log(
            &format!("Fetched {batch_len} contacts (offset={offset})."),
            verbose,
        );
        emails.extend(
            body.contacts
                .into_iter()
                .filter_map(|c| c.email)
                .filter(|email| !email.trim().is_empty()),
        );
        if batch_len < PAGE_LIMIT {
            break;
        }
        offset += batch_len;
    }
    Ok(emails)
}

pub async fn fetch_contacts(api_key: &str, list_id: &str, verbose: bool) -> Result<Vec<String>> {
    let client = Client::builder().timeout(std::time::Duration::from_secs(30)).build()?;
    fetch_brevo_contacts(&client, API_BASE, api_key, list_id, verbose).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn serve_paginated_contacts() -> (SocketAddr, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let mut seen = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                seen.push(req.lines().next().unwrap_or("").to_string());
                let payload = if req.contains("offset=0") {
                    let contacts = (0..500)
                        .map(|i| format!(r#"{{"email":"a{i}@test.com"}}"#))
                        .collect::<Vec<_>>()
                        .join(",");
                    format!(r#"{{"contacts":[{contacts}]}}"#)
                } else {
                    r#"{"contacts":[{"email":null},{"email":""},{"email":"   "},{"email":"b@test.com"}]}"#.to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
            seen
        });
        (addr, handle)
    }

    #[tokio::test]
    async fn paginates_until_short_batch() {
        let (addr, handle) = serve_paginated_contacts().await;
        let client = Client::new();
        let emails = fetch_brevo_contacts(
            &client,
            &format!("http://{addr}/v3"),
            "key",
            "3",
            false,
        )
        .await
        .unwrap();
        assert_eq!(emails.len(), 501);
        assert_eq!(emails[0], "a0@test.com");
        assert_eq!(emails[500], "b@test.com");
        let seen = handle.await.unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].contains("offset=0") && seen[0].contains("limit=500"));
        assert!(seen[1].contains("offset=500"));
    }
}
