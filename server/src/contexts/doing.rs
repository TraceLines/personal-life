//! 限界上下文（Bounded Context）模块。
//! 本层为应用服务 + 基础设施的务实合并：命令处理、事务与 SQL 在此，
//! 领域不变量由数据库约束与本模块校验共同保证。纯领域规则抽取见 docs/architecture.md。
use crate::shared::*;
use crate::imports::*;

// ---------- T10 项目与实践 ----------

#[derive(Deserialize)]
pub(crate) struct CreateNamedReq { command_id: String, name: String,
                        product_id: Option<Uuid>, delivery_condition: Option<String> }

pub(crate) async fn create_product(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn create_project(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct CreateTaskReq { command_id: String, project_id: Uuid, title: String }

pub(crate) async fn create_task(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct SetTaskStatusReq { command_id: String, task_id: Uuid, status: String }

pub(crate) async fn set_task_status(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) async fn get_project(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct CreateTimelineReq { command_id: String, kind: String, title: String,
                           first_entry: Option<String> }

/// 决策 / 风险 / 约束：独立对象 + 文字时间轴，一句话建立
pub(crate) async fn create_timeline_object(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct AppendTimelineReq { command_id: String, owner_id: Uuid,
                           entry_kind: Option<String>, text: String }

pub(crate) async fn append_timeline(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn get_timeline(State(s): State<AppState>, headers: HeaderMap,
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


// ---------- 对象提升（A40）：任务 -> 子项目，保留来源 ----------

#[derive(Deserialize)]
pub(crate) struct PromoteTaskReq { command_id: String, task_id: Uuid }

pub(crate) async fn promote_task(State(s): State<AppState>, headers: HeaderMap,
                                 Json(req): Json<PromoteTaskReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "promote_task", "task_id": req.task_id});
    let task_id = req.task_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        let (title, parent): (String, Uuid) = sqlx::query_as(
            "SELECT title, project_id FROM tasks WHERE id=$1")
            .bind(task_id).fetch_one(&mut *tx).await?;
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO objects (id, kind) VALUES ($1, 'project')")
            .bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO projects (object_id, name, parent_project_id) \
                     VALUES ($1,$2,$3)")
            .bind(id).bind(&title).bind(parent).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO promotions (id, source_kind, source_id, target_object_id) \
                     VALUES ($1,'task',$2,$3)")
            .bind(Uuid::new_v4()).bind(task_id).bind(id)
            .execute(&mut *tx).await?;
        // 原任务保留、不自动完成、历史 Focus 不迁移
        Ok((tx, serde_json::json!({"project_id": id, "source_task_id": task_id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

// ---------- 约束适用关系（A38）：局部解除不影响其他适用对象 ----------

#[derive(Deserialize)]
pub(crate) struct ApplicabilityReq {
    command_id: String, constraint_id: Uuid, applies_to: Uuid,
}

pub(crate) async fn add_applicability(State(s): State<AppState>, headers: HeaderMap,
                                      Json(req): Json<ApplicabilityReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "add_applicability",
        "constraint_id": req.constraint_id, "applies_to": req.applies_to});
    let (cid, target) = (req.constraint_id, req.applies_to);
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        // 校验确为约束对象
        let kind: String = sqlx::query_scalar("SELECT kind FROM objects WHERE id=$1")
            .bind(cid).fetch_one(&mut *tx).await?;
        if kind != "constraint" { return Err(sqlx::Error::RowNotFound); }
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO applicability (id, constraint_id, applies_to) \
                     VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(id).bind(cid).bind(target).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": id})))
    }).await;
    match result { Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
                   Err(e) => e.into_response() }
}

pub(crate) async fn end_applicability(State(s): State<AppState>, headers: HeaderMap,
                                      Json(req): Json<ApplicabilityReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let payload = serde_json::json!({"op": "end_applicability",
        "constraint_id": req.constraint_id, "applies_to": req.applies_to});
    let (cid, target) = (req.constraint_id, req.applies_to);
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("UPDATE applicability SET valid_until=now() \
                     WHERE constraint_id=$1 AND applies_to=$2 AND valid_until IS NULL")
            .bind(cid).bind(target).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"ended": true})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}

pub(crate) async fn list_applicability(State(s): State<AppState>, headers: HeaderMap,
                                       Query(q): Query<HashMap<String, String>>)
    -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let cid = q.get("constraint").cloned().unwrap_or_default();
    let rows = sqlx::query(
        "SELECT a.id, a.applies_to, a.valid_from, a.valid_until, \
         COALESCE(pr.name, b.title, c.name, '') AS target_title \
         FROM applicability a \
         LEFT JOIN projects pr ON pr.object_id = a.applies_to \
         LEFT JOIN books b ON b.object_id = a.applies_to \
         LEFT JOIN concepts c ON c.object_id = a.applies_to \
         WHERE ($1 = '' OR a.constraint_id::text = $1) ORDER BY a.created_at")
        .bind(&cid).fetch_all(&s.pool).await.unwrap_or_default();
    Json(serde_json::json!({"applicability": rows.iter().map(|r| serde_json::json!({
        "id": r.get::<Uuid, _>("id"),
        "applies_to": r.get::<Uuid, _>("applies_to"),
        "target_title": r.get::<String, _>("target_title"),
        "valid_from": r.get::<DateTime<Utc>, _>("valid_from"),
        "valid_until": r.get::<Option<DateTime<Utc>>, _>("valid_until"),
    })).collect::<Vec<_>>()})).into_response()
}
