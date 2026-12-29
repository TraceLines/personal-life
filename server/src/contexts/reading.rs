//! 限界上下文（Bounded Context）模块。
//! 本层为应用服务 + 基础设施的务实合并：命令处理、事务与 SQL 在此，
//! 领域不变量由数据库约束与本模块校验共同保证。纯领域规则抽取见 docs/architecture.md。
use crate::shared::*;
use crate::imports::*;

// ---------- T09 轻量阅读 ----------

#[derive(Deserialize)]
pub(crate) struct CreateBookReq { command_id: String, title: String, author: Option<String> }

pub(crate) async fn create_book(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct CreatePlanReq { command_id: String, name: String }

pub(crate) async fn create_reading_plan(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct AddPlanEntryReq { command_id: String, plan_id: Uuid, book_id: Uuid,
                         purpose: Option<String> }

pub(crate) async fn add_plan_entry(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct StartReadingReq { command_id: String, book_id: Uuid,
                         resume_reading_id: Option<Uuid> }

pub(crate) async fn start_reading(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct FinishReadingReq { command_id: String, reading_id: Uuid,
                          outcome: String, reflection: Option<String> }

pub(crate) async fn finish_reading(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct AddExcerptReq { command_id: String, book_id: Uuid, text: String,
                       locator: Option<String>, annotation: Option<String> }

pub(crate) async fn add_excerpt(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct AddReflectionReq { command_id: String, book_id: Uuid, content: String,
                          reading_id: Option<Uuid> }

pub(crate) async fn add_reflection(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) async fn get_book(State(s): State<AppState>, headers: HeaderMap,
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


pub(crate) async fn get_plan(State(s): State<AppState>, headers: HeaderMap,
                             Path(id): Path<Uuid>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let plan = sqlx::query("SELECT name, purpose FROM reading_plans WHERE object_id=$1")
        .bind(id).fetch_optional(&s.pool).await.ok().flatten();
    let Some(plan) = plan else {
        return (StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error": "计划不存在"}))).into_response();
    };
    let entries = sqlx::query(
        "SELECT e.book_id, b.title, e.purpose, e.sort_order, \
         (SELECT status FROM readings r WHERE r.book_id = e.book_id \
          ORDER BY r.started_at DESC LIMIT 1) AS latest_status \
         FROM reading_plan_entries e JOIN books b ON b.object_id = e.book_id \
         WHERE e.plan_id=$1 ORDER BY e.sort_order, b.title")
        .bind(id).fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({
        "id": id, "name": plan.get::<String, _>("name"),
        "purpose": plan.get::<Option<String>, _>("purpose"),
        "entries": entries.iter().map(|r| serde_json::json!({
            "book_id": r.get::<Uuid, _>("book_id"),
            "title": r.get::<String, _>("title"),
            "purpose": r.get::<Option<String>, _>("purpose"),
            "latest_status": r.get::<Option<String>, _>("latest_status"),
        })).collect::<Vec<_>>(),
    })).into_response()
}
