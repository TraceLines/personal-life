//! 共享内核：认证、命令回执幂等、应用状态。
pub(crate) mod imports {
pub(crate) use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Json},
    routing::{get, post},
    Router,
};
pub(crate) use chrono::{DateTime, Utc};
pub(crate) use hmac::{Hmac, Mac};
pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use sha2::{Digest, Sha256};
pub(crate) use sqlx::{postgres::PgPoolOptions, PgPool, Row};
pub(crate) use std::collections::HashMap;
pub(crate) use tower_http::services::{ServeDir, ServeFile};
pub(crate) use uuid::Uuid;

}
use crate::imports::*;
pub(crate) type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) pool: PgPool,
    pub(crate) password: String,
    pub(crate) secret: String,
    pub(crate) docs_dir: String,
}

pub(crate) fn sign(secret: &str, msg: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(msg.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub(crate) fn authed(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(cookie) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    for part in cookie.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("session=") {
            if let Some((exp, sig)) = v.split_once('.') {
                let exp_ts: i64 = exp.parse().unwrap_or(0);
                if exp_ts > Utc::now().timestamp() && sign(&state.secret, exp) == sig {
                    return true;
                }
            }
        }
    }
    false
}

pub(crate) fn unauthorized() -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error": "unauthorized"})))
}

#[derive(Deserialize)]
pub(crate) struct LoginReq { password: String }

pub(crate) async fn login(State(s): State<AppState>, Json(req): Json<LoginReq>) -> impl IntoResponse {
    if req.password != s.password {
        return (StatusCode::UNAUTHORIZED, HeaderMap::new(),
                Json(serde_json::json!({"error": "密码不对"})));
    }
    let exp = (Utc::now().timestamp() + 30 * 86400).to_string();
    let sig = sign(&s.secret, &exp);
    let mut headers = HeaderMap::new();
    headers.insert(header::SET_COOKIE,
        format!("session={exp}.{sig}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000")
            .parse().unwrap());
    (StatusCode::OK, headers, Json(serde_json::json!({"ok": true})))
}

pub(crate) async fn me(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if authed(&s, &headers) {
        Json(serde_json::json!({"ok": true})).into_response()
    } else {
        unauthorized().into_response()
    }
}


pub(crate) async fn run_command<F, Fut>(s: &AppState, command_id: &str, payload: &serde_json::Value, f: F)
    -> Result<serde_json::Value, (StatusCode, Json<serde_json::Value>)>
where F: FnOnce(sqlx::Transaction<'static, sqlx::Postgres>) -> Fut,
      Fut: std::future::Future<Output = Result<(sqlx::Transaction<'static, sqlx::Postgres>,
                                                  serde_json::Value), sqlx::Error>>
{
    let hash = hex::encode(Sha256::digest(payload.to_string().as_bytes()));
    if let Ok(Some(row)) = sqlx::query(
        "SELECT payload_hash, response FROM command_receipts WHERE command_id = $1")
        .bind(command_id).fetch_optional(&s.pool).await {
        if row.get::<String, _>("payload_hash") != hash {
            return Err((StatusCode::CONFLICT,
                Json(serde_json::json!({"error": "command_id 已用于不同负载"}))));
        }
        return Ok(row.get("response"));
    }
    let tx = s.pool.begin().await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({"error": e.to_string()}))))?;
    let (mut tx, response) = f(tx).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({"error": e.to_string()}))))?;
    sqlx::query("INSERT INTO command_receipts (command_id, payload_hash, response) \
                 VALUES ($1, $2, $3)")
        .bind(command_id).bind(&hash).bind(&response)
        .execute(&mut *tx).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()}))))?;
    tx.commit().await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({"error": e.to_string()}))))?;
    Ok(response)
}


pub(crate) fn fingerprint(content: &str) -> String {
    hex::encode(Sha256::digest(content.as_bytes()))
}
