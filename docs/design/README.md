# Personal Life System · 个人生活系统

**V0.0.2 技术基线 ｜ V0.1 详细设计进行中 · DD-02-C**

长期运行在个人 N100 上的生活系统。你留下记录、建立联系、改变观察方式。私人助手在授权领域承担生活管理、教学、研究与决策辅助。关闭助手后，记录、检索、关系和视角仍然可用。

> 事件说明发生了什么，时间块说明时间投入到了哪里。日历让两者在同一条时间轴上可见。

**当前进度**　[DD-01 真实使用场景](docs/02-domain/dd-01.md) 已记录阅读、认识与做事三个案例。Q11–Q13 已确认。[DD-02-A 对象判断与分类](docs/02-domain/dd-02-a.md)和[约束对象设计](docs/02-domain/constraint.md)已记录。[DD-02-B 统一基础结构](docs/02-domain/dd-02-b.md)已确认。[DD-02-C 对象能力与生命周期](docs/02-domain/dd-02-c.md)已形成首轮行为提案，下一步为 DD-02-D 阅读领域。未启动代码开发。见[一致性审计](docs/07-delivery/audit.md)。

- [Focus](docs/02-domain/focus.md) 只记主动投入，可独立开始或从书籍、项目开始。默认正计时，可倒计时。同一人全局串行，结束后自动汇总。
- [部署基线](docs/06-architecture/runtime.md) 采用 Rust + Axum、React + TypeScript + Vite、PostgreSQL。开发机构建，Ubuntu VM111 运行，Axum 同源提供静态前端与 API。
- [决策记录](docs/adr/index.md) 保留旧方案及替代理由。8 GiB 为扩容选项。仅修订设计，[V0.1 实施与验收](docs/07-delivery/plan.md) 尚未启动。

## 设计地图

| 工作包 | 要解决的问题 | 设计依据 |
|---|---|---|
| WP01 | 哪些原则不能因换模型或换设备丢失？ | [愿景、范围与统一语言](docs/00-foundation/charter.md) |
| WP02 | 系统边界在哪里，信息怎样流动？ | [系统结构与演化](docs/01-system/structure.md) |
| WP03 | 如何观察结果，何时调整，何时保持安静？ | [反馈回路与洞察](docs/01-system/feedback.md) |
| WP04 | 哪个领域对事实负责？ | [对象分类](docs/02-domain/dd-02-a.md) · [领域地图](docs/02-domain/contexts.md) · [Focus](docs/02-domain/focus.md) · [事件风暴与业务规则](docs/02-domain/scenarios.md) |
| WP05 | 概念、文档、事件怎样保持独立又能连接？ | [对象与时间](docs/03-data/model.md) · [文档与迁移](docs/03-data/documents.md) · [视角与交互](docs/04-views/views.md) · [助手授权](docs/05-agent/access.md) |
| WP06 | 如何在 N100 上落地并证明可以恢复？ | [部署与恢复](docs/06-architecture/runtime.md) · [架构决策与待决策项](docs/adr/index.md) · [V0.1 工作包与验收](docs/07-delivery/plan.md) |

## 详细设计进度

| 设计 | 范围 | 状态 |
|---|---|---|
| [DD-02-A](docs/02-domain/dd-02-a.md) | 对象分类、精确引用、提升 | 原则已确认 |
| [DD-02-B](docs/02-domain/dd-02-b.md) | 最小身份、详情、时间与全局浏览 | 已确认，细节见文内提案 |
| [DD-02-C](docs/02-domain/dd-02-c.md) | 能力、命令、状态转换、历史保护 | 提案，见 Q14、Q15 |
| DD-02-D 至 H | 阅读、认识、做事、公共资源、目录复核 | 后续详细设计 |

## 阅读与维护

- 想检查它是否符合生活习惯，先看[场景推演](docs/02-domain/scenarios.md)和[视角](docs/04-views/views.md)。
- 想开始开发，先看[范围与验收](docs/07-delivery/plan.md)，按工作项回到领域规则和数据契约。
- 想更换设备或软件，先看[开放导出](docs/03-data/documents.md)和[恢复演练](docs/06-architecture/runtime.md)。

全文使用三种状态。**已确定**指用户在需求讨论中已明确或认可的原则。**设计提案**指本次为落地选择的具体方案，允许由验证结果修正。**待决策**指会影响后续实施的分歧或缺失条件，集中登记在[决策表](docs/adr/index.md)。首页列出的已选技术及决策表中的已确定项优先。除明确标注为已确定外，字段、技术、界面、阶段安排与验收阈值均属设计提案。

本地 Git 仓库管理设计文档。原始环境清单、私人示例、运行数据和备份不纳入版本管理。部署所需的非敏感摘要见[运行架构](docs/06-architecture/runtime.md)。

需求改变时，先更新对应原则或领域规则，再补决策记录与反例测试。保留被替代决策的理由。文档目录按主题合并，避免同一条规则在多处平行维护。
