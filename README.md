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

## 本地构建并部署到 VM111

前提：Mac 上有 Docker（OrbStack 或 Docker Desktop），能 SSH 到 VM111（192.168.50.214）。

### 1. Mac 上构建 linux/amd64 镜像并导出

```bash
git clone https://github.com/TraceLines/personal-life.git
cd personal-life
docker buildx build --platform linux/amd64 -t personal-life:latest --load .
docker save personal-life:latest | gzip > personal-life-image.tar.gz
```

### 2. 本地冒烟测试（可选但推荐）

```bash
cp .env.example .env   # 改掉三个值
docker compose up -d
open http://localhost:8787
docker compose down
```

### 3. 传到 VM111 并部署

```bash
scp personal-life-image.tar.gz docker-compose.deploy.yml .env.example libai@192.168.50.214:~/
ssh libai@192.168.50.214
gunzip -c personal-life-image.tar.gz | sudo docker load
cp .env.example .env   # 改掉三个值，与本地测试用不同的密码
sudo docker compose -f docker-compose.deploy.yml up -d
curl http://localhost:8787/api/health
```

浏览器打开 http://192.168.50.214:8787 登录验证。

### 4. 以后发版

重复 1 和 3；VM111 上 `docker compose -f docker-compose.deploy.yml up -d` 会用新镜像重建 app 容器，数据卷不动。数据库迁移在 app 启动时自动执行。
