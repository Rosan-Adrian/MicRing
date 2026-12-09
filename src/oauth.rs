// Swaps the code from Discord's AUTHORIZE for tokens, and refreshes them, at discord.com/api/oauth2/token.

use std::sync::RwLock;

use crate::http;
use crate::json::Json;
use crate::secrets::Secrets;
use crate::util;

static TOKEN_URL: RwLock<String> = RwLock::new(String::new());
const DISCORD_TOKEN_URL: &str = "https://discord.com/api/oauth2/token";

/// Only for --session-test, to talk to tools\FakeDiscord instead of Discord.
pub fn set_token_url(url: &str) {
    *TOKEN_URL.write().unwrap() = url.to_string();
}

fn token_url() -> String {
    let url = TOKEN_URL.read().unwrap();
    if url.is_empty() { DISCORD_TOKEN_URL.to_string() } else { url.clone() }
}

pub struct OAuthError {
    pub error: String, // Discord's "error" code, "http_NNN", or "network" when there was no HTTP answer
    pub message: String,
}

pub fn exchange_code(secrets: &mut Secrets, client_id: &str, code: &str, redirect_uri: &str) -> Result<(), OAuthError> {
    let mut form = vec![
        ("client_id", client_id.to_string()),
        ("client_secret", secrets.client_secret.clone()),
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
    ];
    if !redirect_uri.is_empty() {
        form.push(("redirect_uri", redirect_uri.to_string()));
    }
    match post(&form) {
        Ok(reply) => apply(secrets, &reply),
        Err(e) if !redirect_uri.is_empty() && e.message.to_ascii_lowercase().contains("redirect") => {
            // Codes from RPC are sometimes issued without a redirect URI; try once more without it.
            util::log("Token exchange refused the redirect URI; trying without it.");
            form.retain(|(k, _)| *k != "redirect_uri");
            let reply = post(&form)?;
            apply(secrets, &reply)
        }
        Err(e) => Err(e),
    }
}

pub fn refresh(secrets: &mut Secrets, client_id: &str) -> Result<(), OAuthError> {
    let form = vec![
        ("client_id", client_id.to_string()),
        ("client_secret", secrets.client_secret.clone()),
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", secrets.refresh_token.clone()),
    ];
    let reply = post(&form)?;
    apply(secrets, &reply)
}

fn apply(secrets: &mut Secrets, reply: &Json) -> Result<(), OAuthError> {
    let access = reply.get("access_token").str().unwrap_or("");
    if access.is_empty() {
        return Err(OAuthError { error: "no_token".into(), message: "Discord did not return an access token".into() });
    }
    secrets.access_token = access.to_string();
    if let Some(refresh) = reply.get("refresh_token").str().filter(|r| !r.is_empty()) {
        secrets.refresh_token = refresh.to_string();
    }
    let seconds = reply.get("expires_in").int(604800);
    secrets.expires_ticks = util::now_ticks() + seconds * util::TICKS_PER_SECOND;
    Ok(())
}

fn post(form: &[(&str, String)]) -> Result<Json, OAuthError> {
    let body = form
        .iter()
        .map(|(k, v)| format!("{}={}", http::form_escape(k), http::form_escape(v)))
        .collect::<Vec<_>>()
        .join("&");
    let headers = "Content-Type: application/x-www-form-urlencoded\r\nAccept: application/json";
    let response = http::request("POST", &token_url(), headers, body.as_bytes())
        .map_err(|message| OAuthError { error: "network".into(), message })?;
    let text = String::from_utf8_lossy(&response.body);
    let parsed = Json::parse(&text); // None for a page that is not JSON (for example from Cloudflare)
    if (200..300).contains(&response.status) {
        return parsed.filter(Json::is_obj).ok_or_else(|| OAuthError {
            error: "bad_reply".into(),
            message: "Discord's answer was not JSON".into(),
        });
    }
    let reply = parsed.unwrap_or(Json::Null);
    let code = reply.get("error").string().unwrap_or_else(|| format!("http_{}", response.status));
    let description = reply
        .get("error_description")
        .string()
        .or_else(|| reply.get("message").string())
        .unwrap_or_else(|| format!("HTTP {} {}", response.status, response.status_text));
    Err(OAuthError { message: format!("{}: {}", code, description), error: code })
}
