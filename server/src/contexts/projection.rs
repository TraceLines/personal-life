//! 限界上下文（Bounded Context）模块。
//! 本层为应用服务 + 基础设施的务实合并：命令处理、事务与 SQL 在此，
//! 领域不变量由数据库约束与本模块校验共同保证。纯领域规则抽取见 docs/architecture.md。
use crate::shared::*;
use crate::imports::*;

// ---------- T04 时间投影 / T05 保存视角 ----------

/// 日历投影：事件点与时间块分层返回，不合并语义
pub(crate) async fn calendar(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn list_views(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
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
pub(crate) struct CreateViewReq { command_id: String, name: String,
                       view_kind: Option<String>, filter: Option<serde_json::Value> }

pub(crate) async fn create_view(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) async fn status_page(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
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

// ---------- 视角执行（A08） ----------

/// 执行保存视角：按 filter.kind / filter.archived 查询，视角不复制数据
pub(crate) async fn run_view(State(s): State<AppState>, headers: HeaderMap,
                             Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let view = sqlx::query("SELECT name, filter FROM saved_views WHERE id=$1")
        .bind(id).fetch_optional(&s.pool).await.ok().flatten();
    let Some(view) = view else {
        return (StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error": "视角不存在"}))).into_response();
    };
    let filter: serde_json::Value = view.get("filter");
    let kind = filter.get("kind").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let show_archived = filter.get("archived").and_then(|v| v.as_bool()).unwrap_or(false);
    let rows = sqlx::query(
        "SELECT o.id, o.kind, COALESCE(c.name, t.name, b.title, rp.name, pr.name, pd.name, tl.title, i.text, '') AS title \
         FROM objects o \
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
        .bind(&kind).bind(show_archived)
        .fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({
        "view_id": id, "name": view.get::<String, _>("name"),
        "items": rows.iter().map(|r| serde_json::json!({
            "id": r.get::<Uuid, _>("id"), "kind": r.get::<String, _>("kind"),
            "title": r.get::<String, _>("title"),
        })).collect::<Vec<_>>(),
    })).into_response()
}

#[derive(Deserialize)]
pub(crate) struct DeleteViewReq { command_id: String, view_id: Uuid }

/// 删除视角不删对象
pub(crate) async fn delete_view(State(s): State<AppState>, headers: HeaderMap,
                                Json(req): Json<DeleteViewReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "delete_view", "view_id": req.view_id});
    let vid = req.view_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("DELETE FROM saved_views WHERE id=$1")
            .bind(vid).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"deleted": vid})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}
