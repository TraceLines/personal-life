#!/usr/bin/env python3
"""路由契约检查：前端所有 /api 调用必须在后端路由表中有对应注册。
每阶段交付前运行：python3 scripts/check-routes.py，缺失即非零退出。"""
import re, sys
from pathlib import Path
root = Path(__file__).resolve().parent.parent
backend = set(re.findall(r'\.route\("(/api/[^"]+)"', (root/'server/src/main.rs').read_text()))
def norm(p): return re.sub(r'\{[^}]+\}', '{}', p)
backend_norm = {norm(b) for b in backend}
missing = []
for f in (root/'web/src').rglob('*.tsx'):
    for m in re.findall(r'[`\'"](/api/[a-zA-Z0-9/_${}.-]+)', f.read_text()):
        path = re.sub(r'\$\{[^}]+\}', '{}', m).split('?')[0].rstrip('/')
        if path not in backend_norm and norm(path) not in backend_norm:
            missing.append((str(f.relative_to(root)), m))
if missing:
    print('前端调用无后端路由：'); [print(' ', a, b) for a, b in sorted(set(missing))]; sys.exit(1)
print(f'路由契约检查通过：后端 {len(backend)} 条路由，前端调用全部有对应注册。')
