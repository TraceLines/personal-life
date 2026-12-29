//! 限界上下文（Bounded Context）模块。
//! 本层为应用服务 + 基础设施的务实合并：命令处理、事务与 SQL 在此，
//! 领域不变量由数据库约束与本模块校验共同保证。纯领域规则抽取见 docs/architecture.md。
use crate::shared::*;
use crate::imports::*;

// ---------- T08 Focus 专注与时间块 ----------

pub(crate) async fn focus_current(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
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
pub(crate) struct FocusStartReq { command_id: String, target_id: Option<Uuid>,
                       countdown_seconds: Option<i64> }

pub(crate) async fn focus_start(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct FocusSessionReq { command_id: String, session_id: Uuid }

pub(crate) async fn focus_pause(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn focus_resume(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn focus_end(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct FocusBackfillReq { command_id: String, target_id: Option<Uuid>,
                          start: DateTime<Utc>, end: DateTime<Utc> }

pub(crate) async fn focus_backfill(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) async fn focus_stats(State(s): State<AppState>, headers: HeaderMap,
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

