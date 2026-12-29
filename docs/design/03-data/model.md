# WP05 · 对象、关系、事件与时间契约

[领域规则](../02-domain/contexts.md) · [文档资源](documents.md) · [投影](../04-views/views.md)

[分类与提升](../02-domain/dd-02-a.md)决定哪些事物拥有独立身份。[统一结构](../02-domain/dd-02-b.md)已确认。具体写入与归档规则见[生命周期提案](../02-domain/dd-02-c.md)。

**已确定**　时间块与事件具有独立身份，二者并列。结构与自由表达共存。通用能力按需使用。关系有独立身份、类型和属性。本人和 AI 均不能直接改写事实事件。编辑文稿不要求补录历史。

## 设计提案 · 最小逻辑模式

以下是交换语义，物理表可按查询特征拆分。星号表示可选。ID 由主机生成、不复用，不从路径、标题或时间派生。例中短 ID 只为可读性。

| 记录 | 必需信息与可选项 | 规则 |
|---|---|---|
| Object | id, kind, createdAt, updatedAt, revision, policyId, archivedAt* | ownerContext 由 kind 推导。显示名按类型取得，无通用必填标题。lastActivityAt 仅按可见变化计算 |
| Concept | objectId, name, shortDefinition* | 无层级，名称可独立成卡，不自动按名称合并 |
| Theory / OutlineEntry | 理论 ID、层级、名称、来源、可选作者及说明。位置 ID、理论、父分组、顺序、分组名或概念引用 | 分组无环，同一概念可重复放置，移动位置不复制概念 |
| Comment / MasteryChange | id, conceptId, at, policyId，另有评论文字及修正引用，或自评等级及可选说明 | 评论可删，修正可追加，删除后保留修正文本且不回显被删内容。等级历史独立保存 |
| InboxItem | objectId, itemKind, text, status | question 是采集种类，open / done 可逆 |
| Book / ReadingPlan | 独立 ID、标题、可选说明 | 计划条目引用书，携带目的、范围与估算。清单用视角 |
| Reading / Excerpt | 阅读经历 ID、书、起止、目的、结束方式、短评。摘录 ID、书、原文、定位、可选经历 | 同书可重读，扉页按次投影。书籍时间块可标记同书经历，非第二份投入 |
| Product / Project（Q11） | 产品 ID、项目 ID、可选父项目或产品、交付条件、状态 | 项目可独立，父链无环，项目完成不关闭产品 |
| Phase / Task | 从属 ID、项目、名称、顺序。任务另有状态、可选阶段、计划日期、说明与完成时间 | 阶段与任务须在同一项目。清单、看板与时间轴共享任务 |
| Constraint | 独立 ID、首条短文本、可选类别与来源 | [约束](../02-domain/constraint.md)当前内容和有效状态按已确认条目推导，适用范围由关系表达 |
| Decision / Risk | 各自 objectId、首条短内容、可选标题、授权策略 | 分库检索，独立创建，多对多关联，不要求项目外键 |
| TimelineEntry | id, ownerId, kind, text, occurredAt, recordedAt, policyId, refersTo* | 只属一个决策、风险或约束，保留确认顺序。首条与后续文字追加，同一时刻以记录顺序稳定显示。改判与普通思考分开，更正指向原条，重复命令不重复追加 |
| PreciseReference | 来源、目标所属 ID、从属类型、条目 ID、策略 | 按 DD-02-A 允许类型检查归属与权限，不将所有条目开放为通用端点 |
| PromotionSource | 新目标、来源定位、策略 | 用于保留提升来路，允许指定原任务或文稿，不扩大通用引用清单 |
| RelationType | key, version, forward, inverse, directed, sourceKinds, targetKinds, layerRule, cycleRule | 定义不覆写，弃用后禁止新建，不删除历史版本 |
| Relation | id, typeKey, typeVersion, fromId, toId, status, actor, recordedAt, policyId, validFrom*, validTo*, evidence*, note* | 端点是对象，证据可引用文档，须有独立授权 |
| Document | id, format, locator, policyId, fingerprint, availability | 正文字节以文件为准；路径只作定位 |
| Binding | id, objectId, documentId, role, policyId | 文稿可无绑定。按允许类型可定位阅读经历。可多对多；主正文按对象和角色唯一，参考材料允许多份 |
| TimeEstimate | targetId, amount, unit, basis, conversion*, asOf | 对象的可选时间目标，与单次倒计时分离。缺少天数口径或人日换算规则时不计算对应偏差 |
| FocusSession | id, personId, targetId*, mode, countdownSeconds*, status, startedAt, endedAt*, revision, policyId | 正计时默认无目标秒数，倒计时目标为正；同一人全局至多一个运行会话 |
| TimeBlock | objectId, personId, start, end*, zone, status, source, sessionId*, readingId*, note* | 补录可无会话；有效区间按本人排斥重叠，时长由绝对时刻派生。开放块未闭合前仅作预览 |
| Event | id, action, subjectId, actor, occurredAt, recordedAt, zone, commandId, policyId, correctsId* | 保存动作和引用，不复制正文；只追加 |
| View | id, name, version, query, presentation, policyId | 定义可移植，查询结果可丢弃重算 |
| Proposal | id, targetId, purpose, baseRevision, sourceRefs, policyId, status, payload | 草案独立，目标版本不符重新审核 |

业务字段由所属领域校验。普通结构化短文本可直接编辑，时间轴明确变更及更正走追加规则，正文只有一个权威位置。默认不将每个设备采样提升为独立通用对象。未来领域另有以下契约。

| 对象 | 结构化部分 | 内容与历史 |
|---|---|---|
| 日记、念头、体验 | 日期、简短正文、类型 | 可关联长文，私人默认拒绝 AI |
| 周月季年计划、总结、目标 | 周期区间、关联目标、状态 | 自由 Markdown，文档编辑不产生日历痕迹 |
| Expectation / Observation | 指标、值、单位、范围、时点、来源 | 分开存储，偏差按口径派生 |
| Insight | 陈述、作者、适用范围、验证状态 | 关系指向证据、反例、替代解释、后续验证，候选不能冒充事实 |

## 关系词表与演化

| key | 从 → 到 | 正向 / 反向 | 限制 |
|---|---|---|---|
| belongs | Concept → Theory | 被引用于 / 引用 | 同一对端点一条有效边，多个大纲位置共用，移除单个位置不自动解除引用 |
| concerns | InboxItem → Concept | 涉及 / 被提问 | 可跨领域提问 |
| requires | Concept → Concept | 需要前置 / 前置于 | 前置关系无环 |
| applies | Concept → Concept、项目或决策 | 应用于 / 使用了 | 跨层允许，说明应用语境 |
| supports / refutes | 材料对象 → 判断 | 支持或反驳 / 依据或反例 | 不传递，不自动判真 |
| constrains | Constraint → Product 或 Project | 限制 / 受限于 | 按有效期限定适用范围，决策依据另引具体条目 |
| linked_to | Decision、Risk 或 Constraint → 关联对象 | 关联 / 被关联 | 允许无关联，反向可查，权限与时间不传播 |
| focused_on | TimeBlock → 获准目标对象 | 主要投入于 / 收到投入 | 零或一个，独立块无此边，同会话目标一致 |
| related_to | TimeBlock → 获准对象 | 涉及 / 关联时间块 | 多个关联不重复累计 |
| echoes | 新对象 → 过去对象 | 回响于 / 获得回响 | 由本人选择，不改旧内容 |

首版先提供前四种、constrains、linked_to 及 Focus 的两类关系。本人可定义新类型，指定语义、反向名、方向、端点范围、层级与环约束。概念无固定层级，允许跨理论、跨层连接。层级限制只适用于明确声明的理论关系，不能把某个理论的层级继承到概念。对称边按端点 ID 规范化，反向读不重复存边。相同类型同一对端点的重叠有效期不重复建立已确认边；不同依据可追加。候选、确认、拒绝、失效要区分。默认只读已确认且有效的边。修改类型语义创建新版本，迁移需预览受影响边。停用端点不级联抹除历史。

## 时间与痕迹

- 发生时间属于事实，记录时间由主机写入。时刻用 UTC 保存并保留来源时区；纯日期保留日历日期，不捏造午夜时刻。计划区间与关系有效区间采用左闭右开。回响有自己的发生时间和原对象引用。
- 会话的 targetId 提供启动上下文，块的主归属以 focused_on 为准，两者在同一事务内校验一致。切换对象开启新会话。独立开始或补录时允许两者同时为空，不生成虚构目标。仅明确允许汇总的组成边可向上传播，遇多路径按块去重。归档对象保留引用，不把同名新对象当作原目标。
- [Focus](../02-domain/focus.md) 按区间与查询窗相交取块，开放块实时预览。块的校正由 Focus 处理，禁止用 Event 代存区间。开始、暂停、恢复、结束的命令回执不投影成生活事件。
- 日历中的事件按发生时间分桶，按本人的显示时区换算。日期型保持原日。计划所覆盖的一周与创建计划的那一天可不同。未来安排如需叠加，单独标明“计划”，不计入已发生。
- 约束、决策与风险的文字时间轴属于对象内容，不逐条复制到生活日历。项目关闭不级联删除引用对象。
- 仅将明确配置的领域行为投影为生活事件。V0.1 默认 ConceptCreated、QuestionRaised 入历，关系维护、文件索引、草案和视角编辑不入历。不提供独立“添加事件”、拖移或编辑事实的入口。筛选不影响原始事件。
- 写命令携带 commandId 和期望版本。相同主体相同命令重试返回原回执，不同负载复用同一 ID 时拒绝。事务中原子写入领域数据、事件及回执。多事件以命令和序号唯一。失败无残留。
- 事实误记只能由来源领域追加更正并指向被更正事实，禁止更正链成环与并发分叉。默认按有效结果显示，详情能看原动作。正文编辑不是事实更正。引用改名只更新展示名，明确标为当前对象。
- 归档只改变日常展示，保留业务状态、稳定详情与历史引用。永久擦除另走隐私流程，清理关联索引和派生缓存，历史备份的处置见[恢复设计](../06-architecture/runtime.md)。访问被撤销的对象不泄露标题、时间或计数。

## 混合权限示例

C1 是“有效性”，D1 是知识正文，D2 是私人理解评论，Q1 涉及 C1。本人能看到文稿、评论和 Q1。未来教师只获得授权的 C1、D1 和 Q1。如果 Q1 的依据依赖 D2，相关关系与派生内容继承限制。日历点击 C1 只走当前对象授权，事件本身不提供越权通道。
