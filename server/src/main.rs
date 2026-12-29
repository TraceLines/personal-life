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
    docs_dir: String,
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
        "SELECT o.id, o.kind, COALESCE(c.name, t.name, b.title, rp.name, pr.name, pd.name, tl.title, i.text, '') AS title, o.created_at, \
         o.updated_at, o.revision, o.archived_at FROM objects o \
         LEFT JOIN concepts c ON c.object_id = o.id \
         LEFT JOIN inbox_items i ON i.object_id = o.id \
         LEFT JOIN theories t ON t.object_id = o.id \
         LEFT JOIN books b ON b.object_id = o.id \
         LEFT JOIN reading_plans rp ON rp.object_id = o.id \
         LEFT JOIN projects pr ON pr.object_id = o.id \
         LEFT JOIN products pd ON pd.object_id = o.id \
         LEFT JOIN timeline_objects tl ON tl.object_id = o.id \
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
    let mut tables = serde_json::Map::new();
    for table in ["objects", "concepts", "inbox_items", "events",
                  "theories", "outline_entries", "relation_types", "relations",
                  "comments", "mastery_changes", "documents", "bindings",
                  "books", "reading_plans", "reading_plan_entries", "readings",
                  "excerpts", "reading_reflections", "products", "projects",
                  "tasks", "timeline_objects", "timeline_entries",
                  "focus_sessions", "time_blocks", "saved_views"] {
        let q = format!(
            "SELECT COALESCE(json_agg(row_to_json(t)), '[]'::json)::text FROM {table} t");
        let raw: String = sqlx::query_scalar(&q)
            .fetch_one(&s.pool).await.unwrap_or_else(|_| "[]".into());
        tables.insert(table.to_string(),
            serde_json::from_str(&raw).unwrap_or(serde_json::json!([])));
    }
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_DISPOSITION,
             "attachment; filename=\"personal-life-export.json\"".parse().unwrap());
    (h, Json(serde_json::json!({
        "format": "personal-life-export", "version": 1,
        "exported_at": Utc::now(), "tables": tables,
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

    // 首次 docker compose up 时 PostgreSQL 初始化需要几秒，app 先起会连不上；
    // 重试等待而不是 panic，免得靠容器 restart 兜底、日志里一片报错。
    let pool = {
        let mut attempt = 0;
        loop {
            match PgPoolOptions::new().max_connections(5).connect(&db_url).await {
                Ok(pool) => break pool,
                Err(e) if attempt < 30 => {
                    attempt += 1;
                    eprintln!("等待 PostgreSQL 就绪（第 {attempt} 次重试）: {e}");
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
                Err(e) => panic!("连接 PostgreSQL 失败: {e}"),
            }
        }
    };
    for m in [include_str!("../../migrations/0001_init.sql"),
              include_str!("../../migrations/0002_knowledge.sql"),
              include_str!("../../migrations/0003_documents.sql"),
              include_str!("../../migrations/0004_reading.sql"),
              include_str!("../../migrations/0005_doing.sql"),
              include_str!("../../migrations/0006_focus.sql"),
              include_str!("../../migrations/0007_views.sql")] {
        sqlx::raw_sql(m).execute(&pool).await.expect("迁移失败");
    }

    let docs_dir = std::env::var("DOCS_DIR").unwrap_or_else(|_| "data/documents".into());
    std::fs::create_dir_all(&docs_dir).ok();
    let state = AppState { pool, password, secret, docs_dir };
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
        .route("/api/theories", get(list_theories))
        .route("/api/commands/create-theory", post(create_theory))
        .route("/api/theories/{id}/outline", get(get_outline))
        .route("/api/commands/add-outline-entry", post(add_outline_entry))
        .route("/api/relation-types", get(list_relation_types))
        .route("/api/relations", get(list_relations))
        .route("/api/commands/create-relation", post(create_relation))
        .route("/api/concepts/{id}/comments", get(list_comments))
        .route("/api/commands/add-comment", post(add_comment))
        .route("/api/commands/set-mastery", post(set_mastery))
        .route("/api/commands/toggle-inbox", post(toggle_inbox))
        .route("/api/documents", get(list_documents))
        .route("/api/documents/{id}", get(get_document))
        .route("/api/commands/create-document", post(create_document))
        .route("/api/search", get(search))
        .route("/api/books/{id}", get(get_book))
        .route("/api/commands/create-book", post(create_book))
        .route("/api/commands/create-reading-plan", post(create_reading_plan))
        .route("/api/commands/add-plan-entry", post(add_plan_entry))
        .route("/api/commands/start-reading", post(start_reading))
        .route("/api/commands/finish-reading", post(finish_reading))
        .route("/api/commands/add-excerpt", post(add_excerpt))
        .route("/api/commands/add-reflection", post(add_reflection))
        .route("/api/projects/{id}", get(get_project))
        .route("/api/commands/create-product", post(create_product))
        .route("/api/commands/create-project", post(create_project))
        .route("/api/commands/create-task", post(create_task))
        .route("/api/commands/set-task-status", post(set_task_status))
        .route("/api/timeline/{id}", get(get_timeline))
        .route("/api/commands/create-timeline-object", post(create_timeline_object))
        .route("/api/commands/append-timeline", post(append_timeline))
        .route("/api/focus/current", get(focus_current))
        .route("/api/focus/stats", get(focus_stats))
        .route("/api/commands/focus-start", post(focus_start))
        .route("/api/commands/focus-pause", post(focus_pause))
        .route("/api/commands/focus-resume", post(focus_resume))
        .route("/api/commands/focus-end", post(focus_end))
        .route("/api/commands/focus-backfill", post(focus_backfill))
        .route("/api/calendar", get(calendar))
        .route("/api/views", get(list_views))
        .route("/api/commands/create-view", post(create_view))
        .route("/api/status", get(status_page))
        .fallback_service(ServeDir::new(&static_dir)
            .fallback(ServeFile::new(index)))
        .with_state(state);

    let addr = format!("0.0.0.0:{port}");
    println!("personal-life listening on {addr}");
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

// ---------- T02 认识、Inbox 与关系 ----------

async fn list_theories(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let rows = sqlx::query("SELECT object_id, name, layer, source_kind FROM theories \
                            ORDER BY layer, name")
        .fetch_all(&s.pool).await.unwrap_or_default();
    let out: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("object_id"), "name": r.get::<String, _>("name"),
        "layer": r.get::<i32, _>("layer"),
        "source_kind": r.get::<String, _>("source_kind"),
    })).collect();
    Json(out).into_response()
}

#[derive(Deserialize)]
struct CreateTheoryReq { command_id: String, name: String, layer: i32 }

async fn create_theory(State(s): State<AppState>, headers: HeaderMap,
                       Json(req): Json<CreateTheoryReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    if !(1..=3).contains(&req.layer) || req.name.trim().is_empty() {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "层级须为 1-3 且名称非空"}))).into_response();
    }
    let name = req.name.trim().to_string();
    let payload = serde_json::json!({"op": "create_theory", "name": name, "layer": req.layer});
    let layer = req.layer;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, 'theory')")
            .bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO theories (object_id, name, layer) VALUES ($1,$2,$3)")
            .bind(id).bind(&name).bind(layer).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "kind": "theory", "title": name, "layer": layer})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

async fn get_outline(State(s): State<AppState>, headers: HeaderMap,
                     Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let rows = sqlx::query(
        "SELECT e.id, e.parent_id, e.concept_id, e.group_name, e.sort_order, c.name \
         FROM outline_entries e LEFT JOIN concepts c ON c.object_id = e.concept_id \
         WHERE e.theory_id = $1 ORDER BY e.sort_order, e.id")
        .bind(id).fetch_all(&s.pool).await.unwrap_or_default();
    let out: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "parent_id": r.get::<Option<Uuid>, _>("parent_id"),
        "concept_id": r.get::<Option<Uuid>, _>("concept_id"),
        "group_name": r.get::<Option<String>, _>("group_name"),
        "concept_name": r.get::<Option<String>, _>("name"),
        "sort_order": r.get::<i32, _>("sort_order"),
    })).collect();
    Json(out).into_response()
}

#[derive(Deserialize)]
struct AddOutlineReq { command_id: String, theory_id: Uuid,
                       concept_id: Option<Uuid>, group_name: Option<String>,
                       parent_id: Option<Uuid> }

async fn add_outline_entry(State(s): State<AppState>, headers: HeaderMap,
                           Json(req): Json<AddOutlineReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    if req.concept_id.is_none() == req.group_name.is_none() {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "概念与分组二选一"}))).into_response();
    }
    let payload = serde_json::json!({"op": "add_outline", "theory_id": req.theory_id,
        "concept_id": req.concept_id, "group_name": req.group_name,
        "parent_id": req.parent_id});
    let (theory_id, concept_id, group_name, parent_id) =
        (req.theory_id, req.concept_id, req.group_name.clone(), req.parent_id);
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        let max: i32 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(sort_order),0) FROM outline_entries WHERE theory_id=$1")
            .bind(theory_id).fetch_one(&mut *tx).await?;
        sqlx::query("INSERT INTO outline_entries \
                     (id, theory_id, parent_id, concept_id, group_name, sort_order) \
                     VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(id).bind(theory_id).bind(parent_id).bind(concept_id)
            .bind(&group_name).bind(max + 1).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

async fn list_relation_types(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let rows = sqlx::query("SELECT key, forward_name, inverse_name, directed \
                            FROM relation_types ORDER BY key")
        .fetch_all(&s.pool).await.unwrap_or_default();
    let out: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "key": r.get::<String, _>("key"),
        "forward_name": r.get::<String, _>("forward_name"),
        "inverse_name": r.get::<String, _>("inverse_name"),
        "directed": r.get::<bool, _>("directed"),
    })).collect();
    Json(out).into_response()
}

async fn list_relations(State(s): State<AppState>, headers: HeaderMap,
                        Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let object = q.get("object").cloned().unwrap_or_default();
    let rows = sqlx::query(
        "SELECT r.id, r.type_key, r.from_id, r.to_id, r.note, \
         COALESCE(cf.name, tf.name, inf.text, '') AS from_title, \
         COALESCE(ct.name, tt.name, int2.text, '') AS to_title \
         FROM relations r \
         LEFT JOIN concepts cf ON cf.object_id = r.from_id \
         LEFT JOIN theories tf ON tf.object_id = r.from_id \
         LEFT JOIN inbox_items inf ON inf.object_id = r.from_id \
         LEFT JOIN concepts ct ON ct.object_id = r.to_id \
         LEFT JOIN theories tt ON tt.object_id = r.to_id \
         LEFT JOIN inbox_items int2 ON int2.object_id = r.to_id \
         WHERE r.status = 'confirmed' AND ($1 = '' OR r.from_id::text = $1 OR r.to_id::text = $1) \
         ORDER BY r.created_at")
        .bind(&object).fetch_all(&s.pool).await.unwrap_or_default();
    let out: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "type_key": r.get::<String, _>("type_key"),
        "from_id": r.get::<Uuid, _>("from_id"), "to_id": r.get::<Uuid, _>("to_id"),
        "from_title": r.get::<String, _>("from_title"),
        "to_title": r.get::<String, _>("to_title"),
        "note": r.get::<Option<String>, _>("note"),
    })).collect();
    Json(out).into_response()
}

#[derive(Deserialize)]
struct CreateRelationReq { command_id: String, type_key: String,
                           from_id: Uuid, to_id: Uuid }

async fn create_relation(State(s): State<AppState>, headers: HeaderMap,
                         Json(req): Json<CreateRelationReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "create_relation", "type_key": req.type_key,
        "from_id": req.from_id, "to_id": req.to_id});
    let (type_key, from_id, to_id) = (req.type_key.clone(), req.from_id, req.to_id);
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        // requires 前置关系无环：沿 requires 边从 to 出发不能回到 from
        if type_key == "requires" {
            let cycle: bool = sqlx::query_scalar(
                "WITH RECURSIVE reach(id) AS ( \
                   SELECT to_id FROM relations WHERE type_key='requires' AND from_id=$1 \
                   UNION SELECT r.to_id FROM relations r JOIN reach ON r.from_id = reach.id \
                   WHERE r.type_key='requires') \
                 SELECT EXISTS (SELECT 1 FROM reach WHERE id = $2)")
                .bind(to_id).bind(from_id).fetch_one(&mut *tx).await?;
            if cycle || from_id == to_id {
                return Err(sqlx::Error::RowNotFound);
            }
        }
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO relations (id, type_key, from_id, to_id) VALUES ($1,$2,$3,$4) \
                     ON CONFLICT (type_key, from_id, to_id, status) DO NOTHING")
            .bind(id).bind(&type_key).bind(from_id).bind(to_id)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

async fn list_comments(State(s): State<AppState>, headers: HeaderMap,
                       Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let rows = sqlx::query(
        "SELECT id, text, refers_to, created_at FROM comments \
         WHERE concept_id = $1 AND deleted_at IS NULL ORDER BY created_at")
        .bind(id).fetch_all(&s.pool).await.unwrap_or_default();
    let comments: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "text": r.get::<String, _>("text"),
        "refers_to": r.get::<Option<Uuid>, _>("refers_to"),
        "created_at": r.get::<DateTime<Utc>, _>("created_at"),
    })).collect();
    let mastery = sqlx::query(
        "SELECT level, note, created_at FROM mastery_changes \
         WHERE concept_id = $1 ORDER BY created_at DESC LIMIT 1")
        .bind(id).fetch_optional(&s.pool).await.ok().flatten()
        .map(|r| serde_json::json!({
            "level": r.get::<i32, _>("level"),
            "note": r.get::<Option<String>, _>("note"),
            "created_at": r.get::<DateTime<Utc>, _>("created_at"),
        }));
    Json(serde_json::json!({"comments": comments, "mastery": mastery})).into_response()
}

#[derive(Deserialize)]
struct AddCommentReq { command_id: String, concept_id: Uuid, text: String }

async fn add_comment(State(s): State<AppState>, headers: HeaderMap,
                     Json(req): Json<AddCommentReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let text = req.text.trim().to_string();
    if text.is_empty() {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "评论不能为空"}))).into_response();
    }
    let payload = serde_json::json!({"op": "add_comment",
        "concept_id": req.concept_id, "text": text});
    let concept_id = req.concept_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO comments (id, concept_id, text) VALUES ($1,$2,$3)")
            .bind(id).bind(concept_id).bind(&text).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct SetMasteryReq { command_id: String, concept_id: Uuid, level: i32 }

async fn set_mastery(State(s): State<AppState>, headers: HeaderMap,
                     Json(req): Json<SetMasteryReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    if !(0..=5).contains(&req.level) {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "掌握程度须为 0-5"}))).into_response();
    }
    let payload = serde_json::json!({"op": "set_mastery",
        "concept_id": req.concept_id, "level": req.level});
    let (concept_id, level) = (req.concept_id, req.level);
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO mastery_changes (id, concept_id, level) VALUES ($1,$2,$3)")
            .bind(id).bind(concept_id).bind(level).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "level": level})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct ToggleInboxReq { command_id: String, object_id: Uuid }

async fn toggle_inbox(State(s): State<AppState>, headers: HeaderMap,
                      Json(req): Json<ToggleInboxReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "toggle_inbox", "object_id": req.object_id});
    let object_id = req.object_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let status: String = sqlx::query_scalar(
            "UPDATE inbox_items SET status = CASE WHEN status='open' THEN 'done' ELSE 'open' END \
             WHERE object_id = $1 RETURNING status")
            .bind(object_id).fetch_one(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": object_id, "status": status})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}

// ---------- T03 文档与搜索 ----------

fn fingerprint(content: &str) -> String {
    hex::encode(Sha256::digest(content.as_bytes()))
}

#[derive(Deserialize)]
struct CreateDocumentReq {
    command_id: String,
    title: String,
    content: String,
    object_id: Option<Uuid>,
}

async fn create_document(State(s): State<AppState>, headers: HeaderMap,
                         Json(req): Json<CreateDocumentReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "create_document", "title": req.title,
        "content_hash": fingerprint(&req.content), "object_id": req.object_id});
    // 文件先落盘（临时文件 + 发布），再登记；失败不留半条记录
    let doc_id = Uuid::new_v4();
    let filename = format!("{doc_id}.md");
    let body = format!("---\ndocument_id: {doc_id}\n---\n\n# {}\n\n{}",
                       req.title.trim(), req.content);
    let tmp = format!("{}/.{filename}.tmp", s.docs_dir);
    let dst = format!("{}/{filename}", s.docs_dir);
    if std::fs::write(&tmp, &body).is_err() || std::fs::rename(&tmp, &dst).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": "文件写入失败"}))).into_response();
    }
    let fp = fingerprint(&body);
    let object_id = req.object_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("INSERT INTO documents (id, locator, fingerprint) VALUES ($1,$2,$3)")
            .bind(doc_id).bind(&filename).bind(&fp).execute(&mut *tx).await?;
        if let Some(oid) = object_id {
            sqlx::query("INSERT INTO bindings (id, object_id, document_id) VALUES ($1,$2,$3)")
                .bind(Uuid::new_v4()).bind(oid).bind(doc_id)
                .execute(&mut *tx).await?;
        }
        Ok((tx, serde_json::json!({"id": doc_id, "locator": filename})))
    }).await;
    match result {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => { std::fs::remove_file(&dst).ok(); e.into_response() }
    }
}

async fn list_documents(State(s): State<AppState>, headers: HeaderMap,
                        Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let object = q.get("object").cloned().unwrap_or_default();
    let rows = sqlx::query(
        "SELECT d.id, d.locator, d.availability, d.updated_at, b.object_id \
         FROM documents d LEFT JOIN bindings b ON b.document_id = d.id \
         WHERE ($1 = '' OR b.object_id::text = $1) ORDER BY d.updated_at DESC")
        .bind(&object).fetch_all(&s.pool).await.unwrap_or_default();
    let out: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "locator": r.get::<String, _>("locator"),
        "availability": r.get::<String, _>("availability"),
        "object_id": r.get::<Option<Uuid>, _>("object_id"),
        "updated_at": r.get::<DateTime<Utc>, _>("updated_at"),
    })).collect();
    Json(out).into_response()
}

async fn get_document(State(s): State<AppState>, headers: HeaderMap,
                      Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let row = sqlx::query("SELECT locator, fingerprint FROM documents WHERE id = $1")
        .bind(id).fetch_optional(&s.pool).await.ok().flatten();
    let Some(row) = row else {
        return (StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error": "not found"}))).into_response();
    };
    let locator: String = row.get("locator");
    // 路径越界防护：locator 只允许文件名
    if locator.contains('/') || locator.contains('\\') || locator.contains("..") {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "非法路径"}))).into_response();
    }
    match std::fs::read_to_string(format!("{}/{locator}", s.docs_dir)) {
        Ok(content) => {
            let changed = fingerprint(&content) != row.get::<String, _>("fingerprint");
            Json(serde_json::json!({"id": id, "locator": locator,
                "content": content, "externally_modified": changed})).into_response()
        }
        Err(_) => Json(serde_json::json!({"id": id, "locator": locator,
            "availability": "missing", "content": null})).into_response(),
    }
}

async fn search(State(s): State<AppState>, headers: HeaderMap,
                Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let query = q.get("q").cloned().unwrap_or_default();
    if query.trim().is_empty() { return Json(serde_json::json!([])).into_response(); }
    let pattern = format!("%{}%", query.trim());
    let rows = sqlx::query(
        "SELECT o.id, o.kind, COALESCE(c.name, t.name, i.text, '') AS title \
         FROM objects o \
         LEFT JOIN concepts c ON c.object_id = o.id \
         LEFT JOIN theories t ON t.object_id = o.id \
         LEFT JOIN inbox_items i ON i.object_id = o.id \
         WHERE COALESCE(c.name, t.name, i.text, '') ILIKE $1 \
            OR COALESCE(c.short_definition, '') ILIKE $1 \
         ORDER BY o.created_at DESC LIMIT 100")
        .bind(&pattern).fetch_all(&s.pool).await.unwrap_or_default();
    let mut out: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "kind": r.get::<String, _>("kind"),
        "title": r.get::<String, _>("title"),
    })).collect();
    // 文档正文检索（受管理目录，规模小时直接扫描；索引层后续优化）
    if let Ok(entries) = std::fs::read_dir(&s.docs_dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".md") {
                if let Ok(content) = std::fs::read_to_string(e.path()) {
                    if content.contains(query.trim()) {
                        out.push(serde_json::json!({
                            "id": name.trim_end_matches(".md"),
                            "kind": "document", "title": name }));
                    }
                }
            }
        }
    }
    Json(out).into_response()
}

// ---------- T09 轻量阅读 ----------

#[derive(Deserialize)]
struct CreateBookReq { command_id: String, title: String, author: Option<String> }

async fn create_book(State(s): State<AppState>, headers: HeaderMap,
                     Json(req): Json<CreateBookReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let title = req.title.trim().to_string();
    if title.is_empty() {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "书名不能为空"}))).into_response();
    }
    let payload = serde_json::json!({"op": "create_book", "title": title});
    let author = req.author.clone();
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, 'book')")
            .bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO books (object_id, title, author) VALUES ($1,$2,$3)")
            .bind(id).bind(&title).bind(&author).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "kind": "book", "title": title})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct CreatePlanReq { command_id: String, name: String }

async fn create_reading_plan(State(s): State<AppState>, headers: HeaderMap,
                             Json(req): Json<CreatePlanReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let name = req.name.trim().to_string();
    let payload = serde_json::json!({"op": "create_reading_plan", "name": name});
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, 'reading_plan')")
            .bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO reading_plans (object_id, name) VALUES ($1,$2)")
            .bind(id).bind(&name).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "kind": "reading_plan", "title": name})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct AddPlanEntryReq { command_id: String, plan_id: Uuid, book_id: Uuid,
                         purpose: Option<String> }

async fn add_plan_entry(State(s): State<AppState>, headers: HeaderMap,
                        Json(req): Json<AddPlanEntryReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "add_plan_entry",
        "plan_id": req.plan_id, "book_id": req.book_id});
    let (plan_id, book_id, purpose) = (req.plan_id, req.book_id, req.purpose.clone());
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("INSERT INTO reading_plan_entries (plan_id, book_id, purpose) \
                     VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(plan_id).bind(book_id).bind(&purpose).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"plan_id": plan_id, "book_id": book_id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct StartReadingReq { command_id: String, book_id: Uuid,
                         resume_reading_id: Option<Uuid> }

async fn start_reading(State(s): State<AppState>, headers: HeaderMap,
                       Json(req): Json<StartReadingReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "start_reading", "book_id": req.book_id,
        "resume_reading_id": req.resume_reading_id});
    let (book_id, resume) = (req.book_id, req.resume_reading_id);
    let cmd = req.command_id.clone();
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        // 已有进行中经历则延续，不重复创建
        if let Some(existing) = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM readings WHERE book_id=$1 AND status='reading'")
            .bind(book_id).fetch_optional(&mut *tx).await? {
            return Ok((tx, serde_json::json!({"reading_id": existing, "resumed": true})));
        }
        if let Some(rid) = resume {
            sqlx::query("UPDATE readings SET status='reading', ended_at=NULL \
                         WHERE id=$1 AND book_id=$2 AND status='shelved'")
                .bind(rid).bind(book_id).execute(&mut *tx).await?;
            return Ok((tx, serde_json::json!({"reading_id": rid, "resumed": true})));
        }
        let id = Uuid::new_v4();
        // 预计时间继承书籍默认并快照
        sqlx::query("INSERT INTO readings (id, book_id, estimate_seconds) \
                     SELECT $1, $2, estimate_seconds FROM books WHERE object_id=$2")
            .bind(id).bind(book_id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO events (id, action, subject_id, command_id) \
                     VALUES ($1, 'ReadingStarted', $2, $3)")
            .bind(Uuid::new_v4()).bind(book_id).bind(&cmd).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"reading_id": id, "resumed": false})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct FinishReadingReq { command_id: String, reading_id: Uuid,
                          outcome: String, reflection: Option<String> }

async fn finish_reading(State(s): State<AppState>, headers: HeaderMap,
                        Json(req): Json<FinishReadingReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    if !["completed", "shelved", "abandoned", "browsed"].contains(&req.outcome.as_str()) {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "结果须为 completed/shelved/abandoned/browsed"})))
            .into_response();
    }
    let payload = serde_json::json!({"op": "finish_reading",
        "reading_id": req.reading_id, "outcome": req.outcome});
    let (reading_id, outcome, reflection) =
        (req.reading_id, req.outcome.clone(), req.reflection.clone());
    let cmd = req.command_id.clone();
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let book_id: Uuid = sqlx::query_scalar(
            "UPDATE readings SET status=$1, ended_at=now() \
             WHERE id=$2 AND status='reading' RETURNING book_id")
            .bind(&outcome).bind(reading_id).fetch_one(&mut *tx).await?;
        if let Some(text) = reflection.filter(|t| !t.trim().is_empty()) {
            sqlx::query("INSERT INTO reading_reflections (id, book_id, reading_id, content) \
                         VALUES ($1,$2,$3,$4)")
                .bind(Uuid::new_v4()).bind(book_id).bind(reading_id).bind(text.trim())
                .execute(&mut *tx).await?;
        }
        if outcome == "completed" {
            sqlx::query("INSERT INTO events (id, action, subject_id, command_id) \
                         VALUES ($1, 'ReadingCompleted', $2, $3)")
                .bind(Uuid::new_v4()).bind(book_id).bind(&cmd).execute(&mut *tx).await?;
        }
        Ok((tx, serde_json::json!({"reading_id": reading_id, "status": outcome})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct AddExcerptReq { command_id: String, book_id: Uuid, text: String,
                       locator: Option<String>, annotation: Option<String> }

async fn add_excerpt(State(s): State<AppState>, headers: HeaderMap,
                     Json(req): Json<AddExcerptReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "add_excerpt", "book_id": req.book_id,
        "text_hash": fingerprint(&req.text)});
    let (book_id, text, locator, annotation) =
        (req.book_id, req.text.clone(), req.locator.clone(), req.annotation.clone());
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO excerpts (id, book_id, text, locator, annotation) \
                     VALUES ($1,$2,$3,$4,$5)")
            .bind(id).bind(book_id).bind(&text).bind(&locator).bind(&annotation)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct AddReflectionReq { command_id: String, book_id: Uuid, content: String,
                          reading_id: Option<Uuid> }

async fn add_reflection(State(s): State<AppState>, headers: HeaderMap,
                        Json(req): Json<AddReflectionReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "add_reflection", "book_id": req.book_id,
        "content_hash": fingerprint(&req.content), "reading_id": req.reading_id});
    let (book_id, content, reading_id) =
        (req.book_id, req.content.clone(), req.reading_id);
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO reading_reflections (id, book_id, reading_id, content) \
                     VALUES ($1,$2,$3,$4)")
            .bind(id).bind(book_id).bind(reading_id).bind(content.trim())
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

/// 书籍详情 + 电子扉页投影：历次阅读、短评与回响、摘录
async fn get_book(State(s): State<AppState>, headers: HeaderMap,
                  Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let book = sqlx::query("SELECT title, author, category, estimate_seconds \
                            FROM books WHERE object_id=$1")
        .bind(id).fetch_optional(&s.pool).await.ok().flatten();
    let Some(book) = book else {
        return (StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error": "not found"}))).into_response();
    };
    let readings = sqlx::query(
        "SELECT id, status, purpose, started_at, ended_at FROM readings \
         WHERE book_id=$1 ORDER BY started_at").bind(id)
        .fetch_all(&s.pool).await.unwrap_or_default();
    let reflections = sqlx::query(
        "SELECT id, reading_id, content, written_at FROM reading_reflections \
         WHERE book_id=$1 ORDER BY written_at").bind(id)
        .fetch_all(&s.pool).await.unwrap_or_default();
    let excerpts = sqlx::query(
        "SELECT id, text, locator, annotation, created_at FROM excerpts \
         WHERE book_id=$1 ORDER BY created_at").bind(id)
        .fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({
        "id": id, "title": book.get::<String, _>("title"),
        "author": book.get::<Option<String>, _>("author"),
        "readings": readings.iter().map(|r| serde_json::json!({
            "id": r.get::<Uuid, _>("id"), "status": r.get::<String, _>("status"),
            "purpose": r.get::<Option<String>, _>("purpose"),
            "started_at": r.get::<DateTime<Utc>, _>("started_at"),
            "ended_at": r.get::<Option<DateTime<Utc>>, _>("ended_at"),
        })).collect::<Vec<_>>(),
        "reflections": reflections.iter().map(|r| serde_json::json!({
            "id": r.get::<Uuid, _>("id"),
            "reading_id": r.get::<Option<Uuid>, _>("reading_id"),
            "content": r.get::<String, _>("content"),
            "written_at": r.get::<DateTime<Utc>, _>("written_at"),
        })).collect::<Vec<_>>(),
        "excerpts": excerpts.iter().map(|r| serde_json::json!({
            "id": r.get::<Uuid, _>("id"), "text": r.get::<String, _>("text"),
            "locator": r.get::<Option<String>, _>("locator"),
            "annotation": r.get::<Option<String>, _>("annotation"),
        })).collect::<Vec<_>>(),
    })).into_response()
}

// ---------- T10 项目与实践 ----------

#[derive(Deserialize)]
struct CreateNamedReq { command_id: String, name: String,
                        product_id: Option<Uuid>, delivery_condition: Option<String> }

async fn create_product(State(s): State<AppState>, headers: HeaderMap,
                        Json(req): Json<CreateNamedReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let name = req.name.trim().to_string();
    let payload = serde_json::json!({"op": "create_product", "name": name});
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, 'product')")
            .bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO products (object_id, name) VALUES ($1,$2)")
            .bind(id).bind(&name).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "kind": "product", "title": name})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

async fn create_project(State(s): State<AppState>, headers: HeaderMap,
                        Json(req): Json<CreateNamedReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let name = req.name.trim().to_string();
    let payload = serde_json::json!({"op": "create_project", "name": name,
        "product_id": req.product_id});
    let (product_id, cond) = (req.product_id, req.delivery_condition.clone());
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, 'project')")
            .bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO projects (object_id, name, product_id, delivery_condition) \
                     VALUES ($1,$2,$3,$4)")
            .bind(id).bind(&name).bind(product_id).bind(&cond)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "kind": "project", "title": name})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct CreateTaskReq { command_id: String, project_id: Uuid, title: String }

async fn create_task(State(s): State<AppState>, headers: HeaderMap,
                     Json(req): Json<CreateTaskReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let title = req.title.trim().to_string();
    let payload = serde_json::json!({"op": "create_task",
        "project_id": req.project_id, "title": title});
    let project_id = req.project_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO tasks (id, project_id, title) VALUES ($1,$2,$3)")
            .bind(id).bind(project_id).bind(&title).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "title": title, "status": "todo"})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct SetTaskStatusReq { command_id: String, task_id: Uuid, status: String }

async fn set_task_status(State(s): State<AppState>, headers: HeaderMap,
                         Json(req): Json<SetTaskStatusReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    if !["todo", "doing", "done"].contains(&req.status.as_str()) {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "状态须为 todo/doing/done"}))).into_response();
    }
    let payload = serde_json::json!({"op": "set_task_status",
        "task_id": req.task_id, "status": req.status});
    let (task_id, status) = (req.task_id, req.status.clone());
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("UPDATE tasks SET status=$1, \
                     completed_at = CASE WHEN $1='done' THEN now() ELSE NULL END \
                     WHERE id=$2")
            .bind(&status).bind(task_id).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": task_id, "status": status})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}

/// 项目页：从已有记录恢复上下文（Q13），不保存额外快照
async fn get_project(State(s): State<AppState>, headers: HeaderMap,
                     Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let proj = sqlx::query("SELECT name, product_id, delivery_condition, status \
                            FROM projects WHERE object_id=$1")
        .bind(id).fetch_optional(&s.pool).await.ok().flatten();
    let Some(proj) = proj else {
        return (StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error": "not found"}))).into_response();
    };
    let tasks = sqlx::query("SELECT id, title, status, completed_at FROM tasks \
                             WHERE project_id=$1 ORDER BY sort_order, created_at")
        .bind(id).fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({
        "id": id, "name": proj.get::<String, _>("name"),
        "product_id": proj.get::<Option<Uuid>, _>("product_id"),
        "delivery_condition": proj.get::<Option<String>, _>("delivery_condition"),
        "status": proj.get::<String, _>("status"),
        "tasks": tasks.iter().map(|r| serde_json::json!({
            "id": r.get::<Uuid, _>("id"), "title": r.get::<String, _>("title"),
            "status": r.get::<String, _>("status"),
            "completed_at": r.get::<Option<DateTime<Utc>>, _>("completed_at"),
        })).collect::<Vec<_>>(),
    })).into_response()
}

#[derive(Deserialize)]
struct CreateTimelineReq { command_id: String, kind: String, title: String,
                           first_entry: Option<String> }

/// 决策 / 风险 / 约束：独立对象 + 文字时间轴，一句话建立
async fn create_timeline_object(State(s): State<AppState>, headers: HeaderMap,
                                Json(req): Json<CreateTimelineReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    if !["decision", "risk", "constraint"].contains(&req.kind.as_str()) {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "kind 须为 decision/risk/constraint"})))
            .into_response();
    }
    let title = req.title.trim().to_string();
    let payload = serde_json::json!({"op": "create_timeline_object",
        "kind": req.kind, "title": title});
    let (kind, first) = (req.kind.clone(), req.first_entry.clone());
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, $2)")
            .bind(id).bind(&kind).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO timeline_objects (object_id, title) VALUES ($1,$2)")
            .bind(id).bind(&title).execute(&mut *tx).await?;
        let entry_text = first.unwrap_or_else(|| title.clone());
        sqlx::query("INSERT INTO timeline_entries (id, owner_id, entry_kind, text) \
                     VALUES ($1,$2,'created',$3)")
            .bind(Uuid::new_v4()).bind(id).bind(entry_text)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "kind": kind, "title": title})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct AppendTimelineReq { command_id: String, owner_id: Uuid,
                           entry_kind: Option<String>, text: String }

async fn append_timeline(State(s): State<AppState>, headers: HeaderMap,
                         Json(req): Json<AppendTimelineReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let text = req.text.trim().to_string();
    let payload = serde_json::json!({"op": "append_timeline",
        "owner_id": req.owner_id, "text_hash": fingerprint(&text)});
    let (owner_id, kind) = (req.owner_id,
        req.entry_kind.clone().unwrap_or_else(|| "note".into()));
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO timeline_entries (id, owner_id, entry_kind, text) \
                     VALUES ($1,$2,$3,$4)")
            .bind(id).bind(owner_id).bind(&kind).bind(&text)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

async fn get_timeline(State(s): State<AppState>, headers: HeaderMap,
                      Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let obj = sqlx::query("SELECT o.kind, t.title FROM objects o \
                           JOIN timeline_objects t ON t.object_id = o.id WHERE o.id=$1")
        .bind(id).fetch_optional(&s.pool).await.ok().flatten();
    let Some(obj) = obj else {
        return (StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error": "not found"}))).into_response();
    };
    let entries = sqlx::query("SELECT id, entry_kind, text, occurred_at \
                               FROM timeline_entries WHERE owner_id=$1 ORDER BY seq")
        .bind(id).fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({
        "id": id, "kind": obj.get::<String, _>("kind"),
        "title": obj.get::<String, _>("title"),
        "entries": entries.iter().map(|r| serde_json::json!({
            "id": r.get::<Uuid, _>("id"),
            "entry_kind": r.get::<String, _>("entry_kind"),
            "text": r.get::<String, _>("text"),
            "occurred_at": r.get::<DateTime<Utc>, _>("occurred_at"),
        })).collect::<Vec<_>>(),
    })).into_response()
}

// ---------- T08 Focus 专注与时间块 ----------

async fn focus_current(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let row = sqlx::query(
        "SELECT fs.id, fs.target_id, fs.mode, fs.countdown_seconds, fs.status, \
         fs.started_at, lower(tb.span) AS block_start, \
         COALESCE(b.title, pr.name, '') AS target_title, \
         COALESCE((SELECT SUM(EXTRACT(EPOCH FROM (upper(span)-lower(span)))) \
                   FROM time_blocks WHERE session_id = fs.id AND status='confirmed'), 0) \
           ::float8 AS confirmed_seconds \
         FROM focus_sessions fs \
         LEFT JOIN time_blocks tb ON tb.session_id = fs.id AND tb.status='open' \
         LEFT JOIN books b ON b.object_id = fs.target_id \
         LEFT JOIN projects pr ON pr.object_id = fs.target_id \
         WHERE fs.status IN ('running','paused') ORDER BY fs.started_at DESC LIMIT 1")
        .fetch_optional(&s.pool).await.ok().flatten();
    match row {
        Some(r) => Json(serde_json::json!({
            "session_id": r.get::<Uuid, _>("id"),
            "target_id": r.get::<Option<Uuid>, _>("target_id"),
            "target_title": r.get::<String, _>("target_title"),
            "mode": r.get::<String, _>("mode"),
            "countdown_seconds": r.get::<Option<i64>, _>("countdown_seconds"),
            "status": r.get::<String, _>("status"),
            "started_at": r.get::<DateTime<Utc>, _>("started_at"),
            "block_start": r.get::<Option<DateTime<Utc>>, _>("block_start"),
            "confirmed_seconds": r.get::<f64, _>("confirmed_seconds"),
            "server_now": Utc::now(),
        })).into_response(),
        None => Json(serde_json::json!({"session_id": null})).into_response(),
    }
}

#[derive(Deserialize)]
struct FocusStartReq { command_id: String, target_id: Option<Uuid>,
                       countdown_seconds: Option<i64> }

async fn focus_start(State(s): State<AppState>, headers: HeaderMap,
                     Json(req): Json<FocusStartReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "focus_start", "target_id": req.target_id,
        "countdown_seconds": req.countdown_seconds});
    let (target_id, countdown) = (req.target_id, req.countdown_seconds);
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let sid = Uuid::new_v4();
        let mode = if countdown.is_some() { "count_down" } else { "count_up" };
        sqlx::query("INSERT INTO focus_sessions (id, target_id, mode, countdown_seconds) \
                     VALUES ($1,$2,$3,$4)")
            .bind(sid).bind(target_id).bind(mode).bind(countdown)
            .execute(&mut *tx).await?;
        sqlx::query("INSERT INTO time_blocks (id, session_id, target_id, span, status) \
                     VALUES ($1,$2,$3, tstzrange(now(), NULL, '[)'), 'open')")
            .bind(Uuid::new_v4()).bind(sid).bind(target_id)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"session_id": sid, "status": "running"})))
    }).await;
    match result {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => (StatusCode::CONFLICT,
                   Json(serde_json::json!({"error": "已有运行中的专注会话", "detail": e.1.0})))
            .into_response(),
    }
}

#[derive(Deserialize)]
struct FocusSessionReq { command_id: String, session_id: Uuid }

async fn focus_pause(State(s): State<AppState>, headers: HeaderMap,
                     Json(req): Json<FocusSessionReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "focus_pause", "session_id": req.session_id});
    let sid = req.session_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("UPDATE time_blocks SET span = tstzrange(lower(span), now(), '[)'), \
                     status='confirmed' WHERE session_id=$1 AND status='open'")
            .bind(sid).execute(&mut *tx).await?;
        sqlx::query("UPDATE focus_sessions SET status='paused', revision=revision+1 \
                     WHERE id=$1 AND status='running'")
            .bind(sid).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"session_id": sid, "status": "paused"})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}

async fn focus_resume(State(s): State<AppState>, headers: HeaderMap,
                      Json(req): Json<FocusSessionReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "focus_resume", "session_id": req.session_id});
    let sid = req.session_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let target: Option<Uuid> = sqlx::query_scalar(
            "UPDATE focus_sessions SET status='running', revision=revision+1 \
             WHERE id=$1 AND status='paused' RETURNING target_id")
            .bind(sid).fetch_one(&mut *tx).await?;
        sqlx::query("INSERT INTO time_blocks (id, session_id, target_id, span, status) \
                     VALUES ($1,$2,$3, tstzrange(now(), NULL, '[)'), 'open')")
            .bind(Uuid::new_v4()).bind(sid).bind(target)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"session_id": sid, "status": "running"})))
    }).await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(_) => (StatusCode::CONFLICT,
                   Json(serde_json::json!({"error": "无法恢复：状态冲突或已有运行会话"})))
            .into_response(),
    }
}

async fn focus_end(State(s): State<AppState>, headers: HeaderMap,
                   Json(req): Json<FocusSessionReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "focus_end", "session_id": req.session_id});
    let sid = req.session_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("UPDATE time_blocks SET span = tstzrange(lower(span), now(), '[)'), \
                     status='confirmed' WHERE session_id=$1 AND status='open'")
            .bind(sid).execute(&mut *tx).await?;
        sqlx::query("UPDATE focus_sessions SET status='ended', ended_at=now(), \
                     revision=revision+1 WHERE id=$1 AND status IN ('running','paused')")
            .bind(sid).execute(&mut *tx).await?;
        let total: f64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(EXTRACT(EPOCH FROM (upper(span)-lower(span)))),0)::float8 \
             FROM time_blocks WHERE session_id=$1 AND status='confirmed'")
            .bind(sid).fetch_one(&mut *tx).await?;
        Ok((tx, serde_json::json!({"session_id": sid, "status": "ended",
                                   "total_seconds": total})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}

#[derive(Deserialize)]
struct FocusBackfillReq { command_id: String, target_id: Option<Uuid>,
                          start: DateTime<Utc>, end: DateTime<Utc> }

async fn focus_backfill(State(s): State<AppState>, headers: HeaderMap,
                        Json(req): Json<FocusBackfillReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    if req.end <= req.start {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "结束时间须晚于开始时间"}))).into_response();
    }
    let payload = serde_json::json!({"op": "focus_backfill", "target_id": req.target_id,
        "start": req.start, "end": req.end});
    let (target_id, start, end) = (req.target_id, req.start, req.end);
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO time_blocks (id, target_id, span, status, source) \
                     VALUES ($1,$2, tstzrange($3,$4,'[)'), 'confirmed', 'backfill')")
            .bind(id).bind(target_id).bind(start).bind(end)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id})))
    }).await;
    match result {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(_) => (StatusCode::CONFLICT,
                   Json(serde_json::json!({"error": "与已有时间块重叠，已拒绝，原数据不变"})))
            .into_response(),
    }
}

/// 统计：按窗口与区间的交集计算，左闭右开，跨日分摊（F2 口径）
async fn focus_stats(State(s): State<AppState>, headers: HeaderMap,
                     Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let parse = |k: &str| q.get(k)
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .map(|d| d.with_timezone(&Utc));
    let (Some(from), Some(to)) = (parse("from"), parse("to")) else {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "需要 from/to（RFC3339）"}))).into_response();
    };
    let target = q.get("target").cloned().unwrap_or_default();
    let rows = sqlx::query(
        "SELECT tb.target_id, COALESCE(b.title, pr.name, '独立专注') AS title, \
         SUM(EXTRACT(EPOCH FROM (LEAST(upper(tb.span), $2) - GREATEST(lower(tb.span), $1)))) \
           ::float8 AS seconds, COUNT(*) AS blocks \
         FROM time_blocks tb \
         LEFT JOIN books b ON b.object_id = tb.target_id \
         LEFT JOIN projects pr ON pr.object_id = tb.target_id \
         WHERE tb.status='confirmed' AND tb.span && tstzrange($1,$2,'[)') \
           AND ($3 = '' OR tb.target_id::text = $3) \
         GROUP BY tb.target_id, b.title, pr.name")
        .bind(from).bind(to).bind(&target)
        .fetch_all(&s.pool).await.unwrap_or_default();
    let items: Vec<_> = rows.iter().map(|r| serde_json::json!({
        "target_id": r.get::<Option<Uuid>, _>("target_id"),
        "title": r.get::<String, _>("title"),
        "seconds": r.get::<f64, _>("seconds"),
        "blocks": r.get::<i64, _>("blocks"),
    })).collect();
    let total: f64 = items.iter()
        .map(|i| i["seconds"].as_f64().unwrap_or(0.0)).sum();
    Json(serde_json::json!({"from": from, "to": to,
        "total_seconds": total, "items": items})).into_response()
}

// ---------- T04 时间投影 / T05 保存视角 ----------

/// 日历投影：事件点与时间块分层返回，不合并语义
async fn calendar(State(s): State<AppState>, headers: HeaderMap,
                  Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let parse = |k: &str| q.get(k)
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .map(|d| d.with_timezone(&Utc));
    let (Some(from), Some(to)) = (parse("from"), parse("to")) else {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "需要 from/to"}))).into_response();
    };
    let events = sqlx::query(
        "SELECT e.id, e.action, e.subject_id, e.occurred_at, \
         COALESCE(c.name, t.name, b.title, rp.name, pr.name, pd.name, tl.title, i.text, '') AS title \
         FROM events e \
         LEFT JOIN concepts c ON c.object_id = e.subject_id \
         LEFT JOIN theories t ON t.object_id = e.subject_id \
         LEFT JOIN books b ON b.object_id = e.subject_id \
         LEFT JOIN reading_plans rp ON rp.object_id = e.subject_id \
         LEFT JOIN projects pr ON pr.object_id = e.subject_id \
         LEFT JOIN products pd ON pd.object_id = e.subject_id \
         LEFT JOIN timeline_objects tl ON tl.object_id = e.subject_id \
         LEFT JOIN inbox_items i ON i.object_id = e.subject_id \
         WHERE e.occurred_at >= $1 AND e.occurred_at < $2 ORDER BY e.occurred_at")
        .bind(from).bind(to).fetch_all(&s.pool).await.unwrap_or_default();
    let blocks = sqlx::query(
        "SELECT tb.id, tb.target_id, lower(tb.span) AS start, \
         CASE WHEN upper(tb.span) IS NULL THEN NULL ELSE upper(tb.span) END AS end, \
         tb.status, COALESCE(b.title, pr.name, '独立专注') AS title \
         FROM time_blocks tb \
         LEFT JOIN books b ON b.object_id = tb.target_id \
         LEFT JOIN projects pr ON pr.object_id = tb.target_id \
         WHERE tb.status IN ('open','confirmed') \
           AND tb.span && tstzrange($1,$2,'[)') ORDER BY lower(tb.span)")
        .bind(from).bind(to).fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({
        "from": from, "to": to,
        "events": events.iter().map(|r| serde_json::json!({
            "id": r.get::<Uuid, _>("id"), "action": r.get::<String, _>("action"),
            "subject_id": r.get::<Option<Uuid>, _>("subject_id"),
            "title": r.get::<String, _>("title"),
            "occurred_at": r.get::<DateTime<Utc>, _>("occurred_at"),
        })).collect::<Vec<_>>(),
        "blocks": blocks.iter().map(|r| serde_json::json!({
            "id": r.get::<Uuid, _>("id"),
            "target_id": r.get::<Option<Uuid>, _>("target_id"),
            "title": r.get::<String, _>("title"),
            "start": r.get::<DateTime<Utc>, _>("start"),
            "end": r.get::<Option<DateTime<Utc>>, _>("end"),
            "status": r.get::<String, _>("status"),
        })).collect::<Vec<_>>(),
    })).into_response()
}

async fn list_views(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let rows = sqlx::query("SELECT id, name, view_kind, filter FROM saved_views ORDER BY created_at")
        .fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({"views": rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"), "name": r.get::<String, _>("name"),
        "view_kind": r.get::<String, _>("view_kind"),
        "filter": r.get::<serde_json::Value, _>("filter"),
    })).collect::<Vec<_>>()})).into_response()
}

#[derive(Deserialize)]
struct CreateViewReq { command_id: String, name: String,
                       view_kind: Option<String>, filter: Option<serde_json::Value> }

async fn create_view(State(s): State<AppState>, headers: HeaderMap,
                     Json(req): Json<CreateViewReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let name = req.name.trim().to_string();
    let payload = serde_json::json!({"op": "create_view", "name": name});
    let kind = req.view_kind.clone().unwrap_or_else(|| "objects".into());
    let filter = req.filter.clone().unwrap_or_else(|| serde_json::json!({}));
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO saved_views (id, name, view_kind, filter) VALUES ($1,$2,$3,$4)")
            .bind(id).bind(&name).bind(&kind).bind(&filter)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "name": name})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

/// 状态页：存储、对象计数、文档缺失、开放时间块（异常恢复提示）
async fn status_page(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let count = |q: &'static str| {
        let pool = s.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(q).fetch_one(&pool).await.unwrap_or(-1)
        }
    };
    let objects = count("SELECT COUNT(*) FROM objects").await;
    let events = count("SELECT COUNT(*) FROM events").await;
    let blocks = count("SELECT COUNT(*) FROM time_blocks WHERE status='confirmed'").await;
    let open_blocks = count("SELECT COUNT(*) FROM time_blocks WHERE status='open'").await;
    let docs = count("SELECT COUNT(*) FROM documents").await;
    let db_size: i64 = sqlx::query_scalar(
        "SELECT pg_database_size(current_database())")
        .fetch_one(&s.pool).await.unwrap_or(-1);
    Json(serde_json::json!({
        "objects": objects, "events": events,
        "confirmed_time_blocks": blocks,
        "open_time_blocks": open_blocks,
        "documents": docs, "database_bytes": db_size,
        "docs_dir": s.docs_dir,
        "server_now": Utc::now(),
    })).into_response()
}
