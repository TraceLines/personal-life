//! 限界上下文（Bounded Context）模块。
//! 本层为应用服务 + 基础设施的务实合并：命令处理、事务与 SQL 在此，
//! 领域不变量由数据库约束与本模块校验共同保证。纯领域规则抽取见 docs/architecture.md。
use crate::shared::*;
use crate::imports::*;

// ---------- T02 认识、Inbox 与关系 ----------

pub(crate) async fn list_theories(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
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
pub(crate) struct CreateTheoryReq { command_id: String, name: String, layer: i32 }

pub(crate) async fn create_theory(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn get_outline(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct AddOutlineReq { command_id: String, theory_id: Uuid,
                       concept_id: Option<Uuid>, group_name: Option<String>,
                       parent_id: Option<Uuid> }

pub(crate) async fn add_outline_entry(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn list_relation_types(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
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

pub(crate) async fn list_relations(State(s): State<AppState>, headers: HeaderMap,
                        Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let object = q.get("object").cloned().unwrap_or_default();
    let rows = sqlx::query(
        "SELECT r.id, r.type_key, r.from_id, r.to_id, r.note, rt.forward_name, rt.inverse_name, \
         COALESCE(cf.name, tf.name, inf.text, '') AS from_title, \
         COALESCE(ct.name, tt.name, int2.text, '') AS to_title \
         FROM relations r JOIN relation_types rt ON rt.key = r.type_key \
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
        "forward_name": r.get::<String, _>("forward_name"),
        "inverse_name": r.get::<String, _>("inverse_name"),
    })).collect();
    Json(out).into_response()
}

#[derive(Deserialize)]
pub(crate) struct CreateRelationReq { command_id: String, type_key: String,
                           from_id: Uuid, to_id: Uuid }

pub(crate) async fn create_relation(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn list_comments(State(s): State<AppState>, headers: HeaderMap,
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
        "forward_name": r.get::<String, _>("forward_name"),
        "inverse_name": r.get::<String, _>("inverse_name"),
            "created_at": r.get::<DateTime<Utc>, _>("created_at"),
        }));
    Json(serde_json::json!({"comments": comments, "mastery": mastery})).into_response()
}

#[derive(Deserialize)]
pub(crate) struct AddCommentReq { command_id: String, concept_id: Uuid, text: String }

pub(crate) async fn add_comment(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct SetMasteryReq { command_id: String, concept_id: Uuid, level: i32 }

pub(crate) async fn set_mastery(State(s): State<AppState>, headers: HeaderMap,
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
pub(crate) struct ToggleInboxReq { command_id: String, object_id: Uuid }

pub(crate) async fn toggle_inbox(State(s): State<AppState>, headers: HeaderMap,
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

