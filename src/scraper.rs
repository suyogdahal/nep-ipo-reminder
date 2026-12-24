use anyhow::{bail, Context, Result};
use percent_encoding::percent_decode_str;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderMap, ORIGIN, REFERER, SET_COOKIE};
use reqwest::{Client, Url};
use scraper::Html;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const URL: &str = "https://www.sharesansar.com/existing-issues";
const BROWSER_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36";
const PAGE_SIZE: usize = 20; // ShareSansar rejects larger DataTables page lengths.

pub const TYPE_CONFIG: &[(i32, &str)] = &[
    (1, "IPO"),
    (2, "FPO"),
    (3, "Right Share"),
    (4, "Mutual Fund"),
    (5, "IPO-Local"),
    (7, "Bonds/Debentures"),
    (8, "IPO to Migrant Workers"),
    (9, "IPO for QIIs"),
];

pub fn type_name(type_id: i32) -> Option<&'static str> {
    TYPE_CONFIG
        .iter()
        .find(|(id, _)| *id == type_id)
        .map(|(_, name)| *name)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssueRow {
    pub symbol: String,
    pub company: String,
    pub opening_date: String,
    pub closing_date: String,
    pub issue_manager: String,
    #[serde(rename = "Type")]
    pub issue_type: String,
    #[serde(rename = "TypeId")]
    pub type_id: i32,
}

#[derive(Debug, Deserialize)]
struct DataTableResponse {
    #[serde(rename = "recordsTotal", default)]
    records_total: usize,
    #[serde(default)]
    data: Vec<Value>,
}

fn log(message: &str, verbose: bool) {
    if verbose {
        println!("{message}");
    }
}

/// ShareSansar embeds HTML anchors inside `company.symbol` and `company.companyname`.
/// Extract the visible text so we get the same values as rendering the table in a browser.
pub fn strip_html(input: &str) -> String {
    let fragment = Html::parse_fragment(input);
    fragment
        .root_element()
        .text()
        .collect::<String>()
        .trim()
        .to_string()
}

/// Convert DataTables JSON rows with `status == 0` (Open) into `IssueRow`s.
pub fn rows_from_data(data: &[Value], type_id: i32) -> Vec<IssueRow> {
    let type_name = match type_name(type_id) {
        Some(name) => name,
        None => return Vec::new(),
    };
    let as_text = |v: Option<&Value>| -> String {
        match v {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        }
    };

    data.iter()
        .filter(|row| row.get("status").and_then(Value::as_i64) == Some(0))
        .map(|row| {
            let company = row.get("company");
            IssueRow {
                symbol: strip_html(&as_text(company.and_then(|c| c.get("symbol")))),
                company: strip_html(&as_text(company.and_then(|c| c.get("companyname")))),
                opening_date: as_text(row.get("opening_date")),
                closing_date: as_text(row.get("closing_date")),
                issue_manager: as_text(row.get("issue_manager")),
                issue_type: type_name.to_string(),
                type_id,
            }
        })
        .collect()
}

fn xsrf_from_headers(headers: &HeaderMap) -> Option<String> {
    for value in headers.get_all(SET_COOKIE) {
        let Ok(s) = value.to_str() else { continue };
        let first = s.split(';').next().unwrap_or("");
        if let Some((name, token)) = first.split_once('=') {
            if name.trim() == "XSRF-TOKEN" {
                return Some(percent_decode_str(token.trim()).decode_utf8_lossy().into_owned());
            }
        }
    }
    None
}

pub fn http_client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(BROWSER_UA)
        .default_headers({
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(ACCEPT_LANGUAGE, "en-US,en;q=0.9".parse()?);
            headers
        })
        .cookie_store(true)
        .build()?)
}

/// Fetch open issues for one type via the DataTables AJAX endpoint used by the site.
pub async fn fetch_open_issues(
    client: &Client,
    base_url: &str,
    type_id: i32,
    verbose: bool,
) -> Result<Vec<IssueRow>> {
    if type_name(type_id).is_none() {
        bail!("Unsupported type: {type_id}");
    }
    let url = Url::parse(base_url)?;
    let origin = format!(
        "{}://{}",
        url.scheme(),
        url.host_str().unwrap_or("www.sharesansar.com")
    );

    log(&format!("Loading {url} (type={type_id}) ..."), verbose);
    let page = client
        .get(url.clone())
        .header(ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8")
        .send()
        .await
        .with_context(|| format!("Failed to fetch {url}"))?;
    if !page.status().is_success() {
        bail!("Failed to load {url}: HTTP {}", page.status());
    }
    let mut xsrf = xsrf_from_headers(page.headers()).unwrap_or_default();

    let mut draw = 1u32;
    let mut start = 0usize;
    let mut open_rows = Vec::new();
    let mut total = None;

    loop {
        let resp = client
            .get(url.clone())
            .header(ACCEPT, "application/json, text/javascript, */*; q=0.01")
            .header("X-Requested-With", "XMLHttpRequest")
            .header("X-XSRF-TOKEN", &xsrf)
            .header(ORIGIN, &origin)
            .header(REFERER, url.as_str())
            .query(&[
                ("type", type_id.to_string()),
                ("draw", draw.to_string()),
                ("start", start.to_string()),
                ("length", PAGE_SIZE.to_string()),
                ("search[value]", String::new()),
                ("search[regex]", "false".to_string()),
            ])
            .send()
            .await
            .with_context(|| format!("Failed to fetch AJAX page for type {type_id}"))?;

        if let Some(token) = xsrf_from_headers(resp.headers()) {
            xsrf = token;
        }
        if !resp.status().is_success() {
            bail!(
                "DataTables request for type {type_id} returned HTTP {}",
                resp.status()
            );
        }
        let body: DataTableResponse = resp
            .json()
            .await
            .with_context(|| format!("Invalid JSON for type {type_id}"))?;

        let expected = *total.get_or_insert(body.records_total);
        if body.data.is_empty() {
            if expected > start {
                bail!(
                    "Empty DataTables page for type {type_id} at offset {start} (expected {expected} rows)"
                );
            }
            break;
        }

        open_rows.extend(rows_from_data(&body.data, type_id));
        start += body.data.len();
        draw += 1;
        if start >= expected {
            break;
        }
    }

    log(
        &format!("Type {type_id}: {start} rows scanned, {} open", open_rows.len()),
        verbose,
    );
    Ok(open_rows)
}

pub async fn fetch_all_open_issues(
    type_ids: &[i32],
    verbose: bool,
) -> Result<Vec<IssueRow>> {
    let client = http_client()?;
    let mut rows = Vec::new();
    for &type_id in type_ids {
        rows.extend(fetch_open_issues(&client, URL, type_id, verbose).await?);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strips_html_from_company_fields() {
        assert_eq!(
            strip_html("<a href='https://www.sharesansar.com/company/kpl'>KPL</a>"),
            "KPL"
        );
        assert_eq!(
            strip_html("<a href='https://www.sharesansar.com/company/kpl'>Kantipur &amp; Co.</a>"),
            "Kantipur & Co."
        );
    }

    #[test]
    fn filters_open_rows_and_maps_fields() {
        let data = vec![
            json!({
                "status": -1,
                "opening_date": "2027-01-01",
                "closing_date": "2027-01-06",
                "issue_manager": "Muktinath Capital Limited",
                "company": {"symbol": "<a href='x'>AAA</a>", "companyname": "<a href='x'>Company A</a>"}
            }),
            json!({
                "status": 0,
                "opening_date": "2026-02-05",
                "closing_date": "2026-02-09",
                "issue_manager": "NIC Asia Capital Limited",
                "company": {"symbol": "<a href='x'>HFIL</a>", "companyname": "<a href='x'>Hotel Forest Inn Limited</a>"}
            }),
        ];
        let rows = rows_from_data(&data, 1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].symbol, "HFIL");
        assert_eq!(rows[0].company, "Hotel Forest Inn Limited");
        assert_eq!(rows[0].opening_date, "2026-02-05");
        assert_eq!(rows[0].closing_date, "2026-02-09");
        assert_eq!(rows[0].issue_manager, "NIC Asia Capital Limited");
        assert_eq!(rows[0].issue_type, "IPO");
        assert_eq!(rows[0].type_id, 1);
    }
}
