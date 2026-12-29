# Personal Life System · 个人生活系统

长期运行在个人 N100 上的生活系统。设计文档为权威依据，本仓库为实施代码。

## 技术基线（ADR-015 / ADR-016）
- Rust + Axum 模块化单体，同源提供静态前端与 API
- React + TypeScript + Vite
- PostgreSQL（独立数据库与角色）
- 开发机构建 linux/amd64 镜像，VM111 以 Docker Compose 运行

## 当前进度
- T01 本地最小运行环境：单用户认证、对象登记（概念 / 收集箱）、
  命令回执幂等、领域事件、基本 JSON 导出。验收 A01 / A02。

## 运行
```bash
cp .env.example .env   # 修改其中密码
docker compose up -d --build
# 打开 http://<主机>:8787
```

## 本地开发
```bash
# 后端（需本地 PostgreSQL）
DATABASE_URL=postgres://personal_life:dev@localhost:5432/personal_life \
APP_PASSWORD=dev cargo run --manifest-path server/Cargo.toml
# 前端
cd web && npm install && npm run dev
```
