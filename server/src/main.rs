//! Personal Life System 服务端入口：组装限界上下文并启动。
//! 架构说明见 docs/architecture.md。

mod contexts;
mod shared;

pub(crate) use shared::imports;
use shared::*;
use crate::imports::*;
use contexts::*;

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
              include_str!("../../migrations/0007_views.sql"),
              include_str!("../../migrations/0008_references.sql"),
              include_str!("../../migrations/0009_applicability.sql")] {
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
        .route("/api/objects", get(contexts::system::list_objects))
        .route("/api/objects/{id}", get(contexts::system::get_object))
        .route("/api/commands/create-concept", post(contexts::system::create_concept))
        .route("/api/commands/create-inbox", post(contexts::system::create_inbox))
        .route("/api/events", get(contexts::system::list_events))
        .route("/api/export", get(contexts::system::export))
        .route("/api/theories", get(contexts::knowledge::list_theories))
        .route("/api/commands/create-theory", post(contexts::knowledge::create_theory))
        .route("/api/theories/{id}/outline", get(contexts::knowledge::get_outline))
        .route("/api/commands/add-outline-entry", post(contexts::knowledge::add_outline_entry))
        .route("/api/relation-types", get(contexts::knowledge::list_relation_types))
        .route("/api/relations", get(contexts::knowledge::list_relations))
        .route("/api/commands/create-relation", post(contexts::knowledge::create_relation))
        .route("/api/concepts/{id}/comments", get(contexts::knowledge::list_comments))
        .route("/api/commands/add-comment", post(contexts::knowledge::add_comment))
        .route("/api/commands/set-mastery", post(contexts::knowledge::set_mastery))
        .route("/api/commands/toggle-inbox", post(contexts::knowledge::toggle_inbox))
        .route("/api/documents", get(contexts::documents::list_documents))
        .route("/api/documents/{id}", get(contexts::documents::get_document))
        .route("/api/commands/create-document", post(contexts::documents::create_document))
        .route("/api/search", get(contexts::documents::search))
        .route("/api/books/{id}", get(contexts::reading::get_book))
        .route("/api/plans/{id}", get(contexts::reading::get_plan))
        .route("/api/commands/create-book", post(contexts::reading::create_book))
        .route("/api/commands/create-reading-plan", post(contexts::reading::create_reading_plan))
        .route("/api/commands/add-plan-entry", post(contexts::reading::add_plan_entry))
        .route("/api/commands/start-reading", post(contexts::reading::start_reading))
        .route("/api/commands/finish-reading", post(contexts::reading::finish_reading))
        .route("/api/commands/add-excerpt", post(contexts::reading::add_excerpt))
        .route("/api/commands/add-reflection", post(contexts::reading::add_reflection))
        .route("/api/projects/{id}", get(contexts::doing::get_project))
        .route("/api/commands/create-product", post(contexts::doing::create_product))
        .route("/api/commands/create-project", post(contexts::doing::create_project))
        .route("/api/commands/create-task", post(contexts::doing::create_task))
        .route("/api/commands/set-task-status", post(contexts::doing::set_task_status))
        .route("/api/timeline/{id}", get(contexts::doing::get_timeline))
        .route("/api/commands/create-timeline-object", post(contexts::doing::create_timeline_object))
        .route("/api/commands/append-timeline", post(contexts::doing::append_timeline))
        .route("/api/focus/current", get(contexts::focus::focus_current))
        .route("/api/focus/stats", get(contexts::focus::focus_stats))
        .route("/api/commands/focus-start", post(contexts::focus::focus_start))
        .route("/api/commands/focus-pause", post(contexts::focus::focus_pause))
        .route("/api/commands/focus-resume", post(contexts::focus::focus_resume))
        .route("/api/commands/focus-end", post(contexts::focus::focus_end))
        .route("/api/commands/focus-backfill", post(contexts::focus::focus_backfill))
        .route("/api/calendar", get(contexts::projection::calendar))
        .route("/api/views", get(contexts::projection::list_views))
        .route("/api/commands/create-view", post(contexts::projection::create_view))
        .route("/api/commands/set-policy", post(contexts::system::set_policy))
        .route("/api/commands/archive-object", post(contexts::system::archive_object))
        .route("/api/commands/restore-object", post(contexts::system::restore_object))
        .route("/api/commands/create-reference", post(contexts::system::create_reference))
        .route("/api/references", get(contexts::system::list_references))
        .route("/api/commands/update-document", post(contexts::documents::update_document))
        .route("/api/commands/promote-task", post(contexts::doing::promote_task))
        .route("/api/applicability", get(contexts::doing::list_applicability))
        .route("/api/commands/add-applicability", post(contexts::doing::add_applicability))
        .route("/api/commands/end-applicability", post(contexts::doing::end_applicability))
        .route("/api/views/{id}/run", get(contexts::projection::run_view))
        .route("/api/commands/delete-view", post(contexts::projection::delete_view))
        .route("/api/status", get(contexts::projection::status_page))
        .fallback_service(ServeDir::new(&static_dir)
            .fallback(ServeFile::new(index)))
        .with_state(state);

    let addr = format!("0.0.0.0:{port}");
    println!("personal-life listening on {addr}");
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

