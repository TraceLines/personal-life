//! 限界上下文（Bounded Context）模块。
//! 本层为应用服务 + 基础设施的务实合并：命令处理、事务与 SQL 在此，
//! 领域不变量由数据库约束与本模块校验共同保证。纯领域规则抽取见 docs/architecture.md。
use crate::shared::*;
use crate::imports::*;

#[derive(Serialize)]
pub(crate) struct ObjectOut {
    id: Uuid,
    kind: String,
    title: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    revision: i64,
    archived_at: Option<DateTime<Utc>>,
}

pub(crate) async fn list_objects(State(s): State<AppState>, headers: HeaderMap,
                      Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let kind = q.get("kind").cloned().unwrap_or_default();
    let show_archived = q.get("archived").map(|v| v == "1").unwrap_or(false);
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
         WHERE ($1 = '' OR o.kind = $1) AND ($2 OR o.archived_at IS NULL) \
         ORDER BY o.created_at DESC LIMIT 500")
        .bind(&kind).bind(show_archived).fetch_all(&s.pool).await.unwrap_or_default();
    let out: Vec<ObjectOut> = rows.iter().map(|r| ObjectOut {
        id: r.get("id"), kind: r.get("kind"), title: r.get("title"),
        created_at: r.get("created_at"), updated_at: r.get("updated_at"),
        revision: r.get("revision"), archived_at: r.get("archived_at"),
    }).collect();
    Json(out).into_response()
}

pub(crate) async fn get_object(State(s): State<AppState>, headers: HeaderMap,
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

#[derive(Deserialize)]
pub(crate) struct CreateConceptReq { command_id: String, name: String }

pub(crate) async fn create_concept(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct CreateInboxReq { command_id: String, text: String,
                        #[serde(default = "default_question")] item_kind: String }
pub(crate) fn default_question() -> String { "question".to_string() }

pub(crate) async fn create_inbox(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn list_events(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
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

pub(crate) async fn export(State(s): State<AppState>, headers: HeaderMap,
                           Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    let shareable_only = q.get("scope").map(|v| v == "shareable").unwrap_or(false);
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let mut tables = serde_json::Map::new();
    for table in ["objects", "concepts", "inbox_items", "events",
                  "theories", "outline_entries", "relation_types", "relations",
                  "comments", "mastery_changes", "documents", "bindings",
                  "books", "reading_plans", "reading_plan_entries", "readings",
                  "excerpts", "reading_reflections", "products", "projects",
                  "tasks", "timeline_objects", "timeline_entries",
                  "focus_sessions", "time_blocks", "saved_views",
                  "precise_references", "promotions", "applicability"] {
        let filter = if shareable_only && table == "objects" {
            " WHERE policy_id = 'shareable'"
        } else { "" };
        let q = format!(
            "SELECT COALESCE(json_agg(row_to_json(t)), '[]'::json)::text FROM {table} t{filter}");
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


// ---------- 权限标记（方案 a）与归档（Q15） ----------

#[derive(Deserialize)]
pub(crate) struct SetPolicyReq { command_id: String, object_id: Uuid, policy_id: String }

/// policy_id 取值：private（仅本人，默认）/ shareable（可进入导出与搜索的共享范围）
pub(crate) async fn set_policy(State(s): State<AppState>, headers: HeaderMap,
                               Json(req): Json<SetPolicyReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    if !["private", "shareable"].contains(&req.policy_id.as_str()) {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "policy_id 须为 private/shareable"})))
            .into_response();
    }
    let payload = serde_json::json!({"op": "set_policy",
        "object_id": req.object_id, "policy_id": req.policy_id});
    let (oid, policy) = (req.object_id, req.policy_id.clone());
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("UPDATE objects SET policy_id=$1, revision=revision+1, updated_at=now() \
                     WHERE id=$2")
            .bind(&policy).bind(oid).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": oid, "policy_id": policy})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}

#[derive(Deserialize)]
pub(crate) struct ArchiveReq { command_id: String, object_id: Uuid }

/// 归档：可逆、非级联；目标有未结束 Focus 会话时拒绝（Q15）
pub(crate) async fn archive_object(State(s): State<AppState>, headers: HeaderMap,
                                   Json(req): Json<ArchiveReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "archive", "object_id": req.object_id});
    let oid = req.object_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM focus_sessions \
             WHERE target_id=$1 AND status IN ('running','paused')")
            .bind(oid).fetch_one(&mut *tx).await?;
        if open > 0 {
            return Err(sqlx::Error::RowNotFound);
        }
        sqlx::query("UPDATE objects SET archived_at=now(), revision=revision+1, \
                     updated_at=now() WHERE id=$1 AND archived_at IS NULL")
            .bind(oid).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": oid, "archived": true})))
    }).await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(_) => (StatusCode::CONFLICT,
                   Json(serde_json::json!({"error": "该对象有未结束的专注会话，先结束再归档"})))
            .into_response(),
    }
}

pub(crate) async fn restore_object(State(s): State<AppState>, headers: HeaderMap,
                                   Json(req): Json<ArchiveReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "restore", "object_id": req.object_id});
    let oid = req.object_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("UPDATE objects SET archived_at=NULL, revision=revision+1, \
                     updated_at=now() WHERE id=$1")
            .bind(oid).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": oid, "archived": false})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}

// ---------- 精确引用（A37/A39） ----------

#[derive(Deserialize)]
pub(crate) struct CreateReferenceReq {
    command_id: String, from_object_id: Uuid,
    target_kind: String, target_id: Uuid, note: Option<String>,
}

/// 精确引用从属条目：校验目标存在且所属匹配，伪造所属拒绝
pub(crate) async fn create_reference(State(s): State<AppState>, headers: HeaderMap,
                                     Json(req): Json<CreateReferenceReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "create_reference",
        "from": req.from_object_id, "target_kind": req.target_kind,
        "target_id": req.target_id});
    let (from, kind, target, note) =
        (req.from_object_id, req.target_kind.clone(), req.target_id, req.note.clone());
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        // 解析目标所属，目标不存在则 RowNotFound
        let owner: Uuid = match kind.as_str() {
            "reading" => sqlx::query_scalar(
                "SELECT book_id FROM readings WHERE id=$1")
                .bind(target).fetch_one(&mut *tx).await?,
            "excerpt" => sqlx::query_scalar(
                "SELECT book_id FROM excerpts WHERE id=$1")
                .bind(target).fetch_one(&mut *tx).await?,
            "decision_entry" | "risk_entry" | "constraint_entry" => {
                let expect = kind.trim_end_matches("_entry");
                sqlx::query_scalar(
                    "SELECT te.owner_id FROM timeline_entries te \
                     JOIN objects o ON o.id = te.owner_id \
                     WHERE te.id=$1 AND o.kind=$2")
                    .bind(target).bind(expect).fetch_one(&mut *tx).await?
            }
            _ => return Err(sqlx::Error::RowNotFound),
        };
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO precise_references \
                     (id, from_object_id, target_kind, target_id, owner_id, note) \
                     VALUES ($1,$2,$3,$4,$5,$6) \
                     ON CONFLICT (from_object_id, target_kind, target_id) DO NOTHING")
            .bind(id).bind(from).bind(&kind).bind(target).bind(owner).bind(&note)
            .execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id, "owner_id": owner})))
    }).await;
    match result {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(_) => (StatusCode::UNPROCESSABLE_ENTITY,
                   Json(serde_json::json!({"error": "引用目标不存在或种类不匹配"})))
            .into_response(),
    }
}

pub(crate) async fn list_references(State(s): State<AppState>, headers: HeaderMap,
                                    Query(q): Query<HashMap<String, String>>)
    -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let from = q.get("from").cloned().unwrap_or_default();
    let rows = sqlx::query(
        "SELECT id, target_kind, target_id, owner_id, note FROM precise_references \
         WHERE ($1 = '' OR from_object_id::text = $1) ORDER BY created_at")
        .bind(&from).fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({"references": rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"),
        "target_kind": r.get::<String, _>("target_kind"),
        "target_id": r.get::<Uuid, _>("target_id"),
        "owner_id": r.get::<Uuid, _>("owner_id"),
        "note": r.get::<Option<String>, _>("note"),
    })).collect::<Vec<_>>()})).into_response()
}
