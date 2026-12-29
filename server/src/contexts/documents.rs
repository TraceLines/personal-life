//! 限界上下文（Bounded Context）模块。
//! 本层为应用服务 + 基础设施的务实合并：命令处理、事务与 SQL 在此，
//! 领域不变量由数据库约束与本模块校验共同保证。纯领域规则抽取见 docs/architecture.md。
use crate::shared::*;
use crate::imports::*;

// ---------- T03 文档与搜索 ----------


#[derive(Deserialize)]
pub(crate) struct CreateDocumentReq {
    command_id: String,
    title: String,
    content: String,
    object_id: Option<Uuid>,
}

pub(crate) async fn create_document(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn list_documents(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn get_document(State(s): State<AppState>, headers: HeaderMap,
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

pub(crate) async fn search(State(s): State<AppState>, headers: HeaderMap,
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


#[derive(Deserialize)]
pub(crate) struct UpdateDocumentReq {
    command_id: String, document_id: Uuid, content: String,
    base_fingerprint: Option<String>,
}

/// 更新文稿正文：保留 frontmatter；外部已修改（指纹不一致）时拒绝，避免覆盖
pub(crate) async fn update_document(State(s): State<AppState>, headers: HeaderMap,
                                    Json(req): Json<UpdateDocumentReq>) -> impl IntoResponse {
    if !authed(&s, &headers) { return unauthorized().into_response(); }
    let row = sqlx::query("SELECT locator, fingerprint FROM documents WHERE id=$1")
        .bind(req.document_id).fetch_optional(&s.pool).await.ok().flatten();
    let Some(row) = row else {
        return (StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error": "文稿不存在"}))).into_response();
    };
    let locator: String = row.get("locator");
    if locator.contains('/') || locator.contains('\\') || locator.contains("..") {
        return (StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "定位非法"}))).into_response();
    }
    let path = format!("{}/{locator}", s.docs_dir);
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if let Some(base) = &req.base_fingerprint {
        if fingerprint(&current) != *base {
            return (StatusCode::CONFLICT,
                    Json(serde_json::json!({"error": "文稿已被外部修改，请先刷新再编辑"})))
                .into_response();
        }
    }
    // 保留 frontmatter，替换正文
    let front = if current.starts_with("---") {
        current.splitn(3, "---").nth(1)
            .map(|fm| format!("---{fm}---\n\n")).unwrap_or_default()
    } else { String::new() };
    let body = format!("{front}{}", req.content);
    let tmp = format!("{}/.{locator}.tmp", s.docs_dir);
    if std::fs::write(&tmp, &body).is_err() || std::fs::rename(&tmp, &path).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": "文件写入失败"}))).into_response();
    }
    let fp = fingerprint(&body);
    let payload = serde_json::json!({"op": "update_document",
        "document_id": req.document_id, "content_hash": fp});
    let doc_id = req.document_id;
    let result = run_command(&s, &req.command_id, &payload, |mut tx| async move {
        sqlx::query("UPDATE documents SET fingerprint=$1, updated_at=now(), \
                     availability='available' WHERE id=$2")
            .bind(&fp).bind(doc_id).execute(&mut *tx).await?;
        Ok((tx, serde_json::json!({"id": doc_id, "fingerprint": fp})))
    }).await;
    match result { Ok(v) => Json(v).into_response(), Err(e) => e.into_response() }
}
