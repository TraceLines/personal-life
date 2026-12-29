# 架构与数据结构

> 本文件用 Mermaid 图展示系统结构，随代码演进同步更新。GitHub 可直接渲染。

## 模块结构（目标形态）

```mermaid
flowchart TB
    subgraph web["web/ React + TypeScript"]
        UI["页面与组件<br/>认识 / 阅读 / 做事 / 日历 / Focus"]
    end
    subgraph server["server/ Rust + Axum 模块化单体"]
        API["api/ 路由与请求校验"]
        APP["app/ 命令处理（幂等回执、事务）"]
        DOMAIN["domain/ 领域规则<br/>对象 · 关系 · 阅读 · Focus · 权限"]
        INFRA["infra/ PostgreSQL · 文档文件 · 导出"]
        API --> APP --> DOMAIN
        APP --> INFRA
        DOMAIN -.-> INFRA
    end
    DB[("PostgreSQL")]
    DOCS["Markdown 文档目录"]
    UI -->|"同源 /api"| API
    INFRA --> DB
    INFRA --> DOCS
```

当前状态：server 逻辑集中在 `src/main.rs`（第一阶段为验证闭环），按上图拆分是下一阶段工作，拆分不改变 API 与数据。

## 核心对象模型

```mermaid
erDiagram
    OBJECTS ||--o| CONCEPTS : "kind=concept"
    OBJECTS ||--o| THEORIES : "kind=theory"
    OBJECTS ||--o| BOOKS : "kind=book"
    OBJECTS ||--o| READING_PLANS : "kind=reading_plan"
    OBJECTS ||--o| PRODUCTS : "kind=product"
    OBJECTS ||--o| PROJECTS : "kind=project"
    OBJECTS ||--o| TIMELINE_OBJECTS : "kind=decision/risk/constraint"
    OBJECTS ||--o| INBOX_ITEMS : "kind=inbox"
    OBJECTS ||--o{ RELATIONS : "from"
    OBJECTS ||--o{ RELATIONS : "to"
    OBJECTS ||--o{ EVENTS : "subject"
    OBJECTS ||--o{ BINDINGS : "bound object"
    DOCUMENTS ||--o{ BINDINGS : "document"
    THEORIES ||--o{ OUTLINE_ENTRIES : "outline"
    BOOKS ||--o{ READINGS : "experiences"
    BOOKS ||--o{ EXCERPTS : "excerpts"
    BOOKS ||--o{ READING_REFLECTIONS : "frontispiece"
    READING_PLANS ||--o{ READING_PLAN_ENTRIES : "entries"
    BOOKS ||--o{ READING_PLAN_ENTRIES : "in plans"
    PRODUCTS ||--o{ PROJECTS : "deliveries"
    PROJECTS ||--o{ TASKS : "tasks"
    TIMELINE_OBJECTS ||--o{ TIMELINE_ENTRIES : "timeline"
    FOCUS_SESSIONS ||--o{ TIME_BLOCKS : "blocks"
    OBJECTS ||--o{ TIME_BLOCKS : "target (optional)"
```

统一身份：每个独立对象在 `objects` 中有一行（id / kind / policy_id / revision / archived_at），领域表以 `object_id` 挂接。从属对象（阅读经历、摘录、任务、时间轴条目）有自己的 id 并归属父对象。

## 命令与事件流

```mermaid
sequenceDiagram
    participant U as 用户界面
    participant A as Axum API
    participant DB as PostgreSQL
    U->>A: POST /api/commands/* (command_id)
    A->>DB: 查 command_receipts
    alt 同 command_id 同载荷
        DB-->>A: 原回执
        A-->>U: 返回原结果（不重复执行）
    else 同 command_id 不同载荷
        A-->>U: 409 冲突
    else 新命令
        A->>DB: 事务：领域写入 + 事件 + 回执
        DB-->>A: 提交
        A-->>U: 结果
    end
```

## Focus 状态机

```mermaid
stateDiagram-v2
    [*] --> running: focus-start（全局唯一）
    running --> paused: focus-pause（闭合时间块）
    paused --> running: focus-resume（新时间块）
    running --> ended: focus-end
    paused --> ended: focus-end
    ended --> [*]
    note right of running
        时间块为 tstzrange 左闭右开
        GiST 排斥约束禁止重叠
    end note
```
