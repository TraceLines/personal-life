use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Json},
    routing::{get, post},
    Router,
};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{postgres::PgPoolOptions, PgPool, Row};
use std::collections::HashMap;
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
struct AppState {
    pool: PgPool,
    password: String,
    secret: String,
}

fn sign(secret: &str, msg: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(msg.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

fn authed(state: &AppState, headers: &HeaderMap) -> bool {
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

fn unauthorized() -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error": "unauthorized"})))
}

#[derive(Deserialize)]
struct LoginReq { password: String }

async fn login(State(s): State<AppState>, Json(req): Json<LoginReq>) -> impl IntoResponse {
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

async fn me(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if authed(&s, &headers) {
        Json(serde_json::json!({"ok": true})).into_response()
    } else {
        unauthorized().into_response()
    }
}

#[derive(Serialize)]
struct ObjectOut {
    id: Uuid,
    kind: String,
    title: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    revision: i64,
    archived_at: Option<DateTime<Utc>>,
}

async fn list_objects(State(s): State<AppState>, headers: HeaderMap,
                      Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let kind = q.get("kind").cloned().unwrap_or_default();
    let rows = sqlx::query(
        "SELECT o.id, o.kind, COALESCE(c.name, i.text, '') AS title, o.created_at, \
         o.updated_at, o.revision, o.archived_at FROM objects o \
         LEFT JOIN concepts c ON c.object_id = o.id \
         LEFT JOIN inbox_items i ON i.object_id = o.id \
         WHERE ($1 = '' OR o.kind = $1) ORDER BY o.created_at DESC LIMIT 500")
        .bind(&kind).fetch_all(&s.pool).await.unwrap_or_default();
    let out: Vec<ObjectOut> = rows.iter().map(|r| ObjectOut {
        id: r.get("id"), kind: r.get("kind"), title: r.get("title"),
        created_at: r.get("created_at"), updated_at: r.get("updated_at"),
        revision: r.get("revision"), archived_at: r.get("archived_at"),
    }).collect();
    Json(out).into_response()
}

async fn get_object(State(s): State<AppState>, headers: HeaderMap,
                    Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let row = sqlx::query(
        "SELECT o.id, o.kind, COALESCE(c.name, i.text, '') AS title, \
         c.short_definition, o.created_at, o.updated_at, o.revision, o.archived_at \
         FROM objects o LEFT JOIN concepts c ON c.object_id = o.id \
         LEFT JOIN inbox_items i ON i.object_id = o.id WHERE o.id = $1")
        .bind(id).fetch_optional(&s.pool).await.ok().flatten();
    match row {
        Some(r) => Json(serde_json::json!({
            "id": r.get::<Uuid, _>("id"), "kind": r.get::<String, _>("kind"),
            "title": r.get::<String, _>("title"),
            "short_definition": r.get::<Option<String>, _>("short_definition"),
            "created_at": r.get::<DateTime<Utc>, _>("created_at"),
            "updated_at": r.get::<DateTime<Utc>, _>("updated_at"),
            "revision": r.get::<i64, _>("revision"),
            "archived_at": r.get::<Option<DateTime<Utc>>, _>("archived_at"),
        })).into_response(),
        None => (StatusCode::NOT_FOUND,
                 Json(serde_json::json!({"error": "not found"}))).into_response(),
    }
}

/// 幂等命令执行：同 command_id 同负载返回原回执；同 ID 换负载拒绝（A01/A02）。
async fn run_command<F, Fut>(s: &AppState, command_id: &str, payload: &serde_json::Value, f: F)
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

#[derive(Deserialize)]
struct CreateConceptReq { command_id: String, name: String }

async fn create_concept(State(s): State<AppState>, headers: HeaderMap,
                        Json(req): Json<CreateConceptReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "名称不能为空"}))).into_response();
    }
    let payload = serde_json::json!({"op": "create_concept", "name": name});
    let cmd = req.command_id.clone();
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, 'concept')")
            .bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO concepts (object_id, name) VALUES ($1, $2)")
            .bind(id).bind(&name).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO events (id, action, subject_id, command_id) \
                     VALUES ($1, 'ConceptCreated', $2, $3)")
            .bind(Uuid::new_v4()).bind(id).bind(&cmd).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "kind": "concept", "title": name})))
    }).await;
    match result {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => e.into_response(),
    }
}

#[derive(Deserialize)]
struct CreateInboxReq { command_id: String, text: String,
                        #[serde(default = "default_question")] item_kind: String }
fn default_question() -> String { "question".to_string() }

async fn create_inbox(State(s): State<AppState>, headers: HeaderMap,
                      Json(req): Json<CreateInboxReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let text = req.text.trim().to_string();
    if text.is_empty() {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "内容不能为空"}))).into_response();
    }
    let payload = serde_json::json!({"op": "create_inbox", "text": text,
                                     "item_kind": req.item_kind});
    let cmd = req.command_id.clone();
    let kind = req.item_kind.clone();
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, 'inbox')")
            .bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO inbox_items (object_id, item_kind, text) VALUES ($1,$2,$3)")
            .bind(id).bind(&kind).bind(&text).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO events (id, action, subject_id, command_id) \
                     VALUES ($1, 'QuestionRaised', $2, $3)")
            .bind(Uuid::new_v4()).bind(id).bind(&cmd).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "kind": "inbox", "title": text})))
    }).await;
    match result {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn list_events(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let rows = sqlx::query(
        "SELECT e.id, e.action, e.subject_id, e.occurred_at, \
         COALESCE(c.name, i.text, '') AS title FROM events e \
         LEFT JOIN concepts c ON c.object_id = e.subject_id \
         LEFT JOIN inbox_items i ON i.object_id = e.subject_id \
         ORDER BY e.occurred_at DESC LIMIT 200")
        .fetch_all(&s.pool).await.unwrap_or_default();
    let out: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "action": r.get::<String, _>("action"),
        "subject_id": r.get::<Uuid, _>("subject_id"),
        "occurred_at": r.get::<DateTime<Utc>, _>("occurred_at"),
        "title": r.get::<String, _>("title"),
    })).collect();
    Json(out).into_response()
}

async fn export(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let objects = sqlx::query(
        "SELECT o.id, o.kind, o.policy_id, o.created_at, o.updated_at, o.revision, \
         o.archived_at, c.name, c.short_definition, i.item_kind, i.text, i.status \
         FROM objects o LEFT JOIN concepts c ON c.object_id = o.id \
         LEFT JOIN inbox_items i ON i.object_id = o.id ORDER BY o.created_at")
        .fetch_all(&s.pool).await.unwrap_or_default();
    let objs: Vec<_> = objects.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "kind": r.get::<String, _>("kind"),
        "policy_id": r.get::<String, _>("policy_id"),
        "created_at": r.get::<DateTime<Utc>, _>("created_at"),
        "updated_at": r.get::<DateTime<Utc>, _>("updated_at"),
        "revision": r.get::<i64, _>("revision"),
        "archived_at": r.get::<Option<DateTime<Utc>>, _>("archived_at"),
        "name": r.get::<Option<String>, _>("name"),
        "short_definition": r.get::<Option<String>, _>("short_definition"),
        "item_kind": r.get::<Option<String>, _>("item_kind"),
        "text": r.get::<Option<String>, _>("text"),
        "status": r.get::<Option<String>, _>("status"),
    })).collect();
    let events = sqlx::query("SELECT id, action, subject_id, actor, occurred_at, command_id \
                              FROM events ORDER BY occurred_at")
        .fetch_all(&s.pool).await.unwrap_or_default();
    let evs: Vec<_> = events.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "action": r.get::<String, _>("action"),
        "subject_id": r.get::<Uuid, _>("subject_id"),
        "actor": r.get::<String, _>("actor"),
        "occurred_at": r.get::<DateTime<Utc>, _>("occurred_at"),
        "command_id": r.get::<String, _>("command_id"),
    })).collect();
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_DISPOSITION,
             "attachment; filename=\"personal-life-export.json\"".parse().unwrap());
    (h, Json(serde_json::json!({
        "format_version": 1, "exported_at": Utc::now(),
        "objects": objs, "events": evs,
    }))).into_response()
}

#[tokio::main]
async fn main() {
    let db_url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL 未设置");
    let password = std::env::var("APP_PASSWORD").expect("APP_PASSWORD 未设置");
    let secret = std::env::var("APP_SECRET").unwrap_or_else(|_| password.clone());
    let port: u16 = std::env::var("PORT").ok()
        .and_then(|v| v.parse().ok()).unwrap_or(8787);
    let static_dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "web/dist".into());

    let pool = PgPoolOptions::new().max_connections(5)
        .connect(&db_url).await.expect("连接 PostgreSQL 失败");
    sqlx::raw_sql(include_str!("../../migrations/0001_init.sql"))
        .execute(&pool).await.expect("迁移失败");

    let state = AppState { pool, password, secret };
    let index = format!("{static_dir}/index.html");
    let app = Router::new()
        .route("/api/health", get(|| async { Json(serde_json::json!({"ok": true})) }))
        .route("/api/login", post(login))
        .route("/api/me", get(me))
        .route("/api/objects", get(list_objects))
        .route("/api/objects/{id}", get(get_object))
        .route("/api/commands/create-concept", post(create_concept))
        .route("/api/commands/create-inbox", post(create_inbox))
        .route("/api/events", get(list_events))
        .route("/api/export", get(export))
        .fallback_service(ServeDir::new(&static_dir)
            .fallback(ServeFile::new(index)))
        .with_state(state);

    let addr = format!("0.0.0.0:{port}");
    println!("personal-life listening on {addr}");
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
