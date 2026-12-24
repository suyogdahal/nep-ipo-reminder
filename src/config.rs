use std::env;

pub const LEDGER_PATH: &str = "data/sent_ledger.json";
pub const DEFAULT_FROM_NAME: &str = "IPO Alerts";
pub const DEFAULT_FROM_EMAIL: &str = "noreply@example.com";
pub const DEV_EMAIL: &str = "suyoginusa@gmail.com";
pub const DEFAULT_TYPE_IDS: &[i32] = &[1, 2, 3]; // IPO, FPO, Right Share

#[derive(Debug, Clone)]
pub struct Config {
    pub brevo_api_key: String,
    pub brevo_list_id: String,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_user: String,
    pub smtp_pass: String,
    pub sender_email: String,
    pub sender_name: String,
    pub dedupe_salt: String,
}

impl Config {
    pub fn from_env() -> Result<Self, Vec<&'static str>> {
        let mut missing = Vec::new();
        let require = |key: &'static str, missing: &mut Vec<&'static str>| -> Option<String> {
            match env::var(key) {
                Ok(v) if !v.is_empty() => Some(v),
                _ => {
                    missing.push(key);
                    None
                }
            }
        };

        let brevo_api_key = require("BREVO_API_KEY", &mut missing);
        let brevo_list_id = require("BREVO_LIST_ID", &mut missing);
        let smtp_user = require("BREVO_SMTP_USER", &mut missing);
        let smtp_pass = require("BREVO_SMTP_PASS", &mut missing);
        let dedupe_salt = require("DEDUPE_SALT", &mut missing);

        if !missing.is_empty() {
            return Err(missing);
        }

        let smtp_port = env::var("BREVO_SMTP_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(587);

        Ok(Self {
            brevo_api_key: brevo_api_key.unwrap(),
            brevo_list_id: brevo_list_id.unwrap(),
            smtp_host: env::var("BREVO_SMTP_HOST").unwrap_or_else(|_| "smtp-relay.brevo.com".into()),
            smtp_port,
            smtp_user: smtp_user.unwrap(),
            smtp_pass: smtp_pass.unwrap(),
            sender_email: env::var("BREVO_SENDER_EMAIL")
                .unwrap_or_else(|_| DEFAULT_FROM_EMAIL.into()),
            sender_name: env::var("BREVO_SENDER_NAME")
                .unwrap_or_else(|_| DEFAULT_FROM_NAME.into()),
            dedupe_salt: dedupe_salt.unwrap(),
        })
    }
}
