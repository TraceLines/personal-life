// API 客户端与共享类型（前端分层：api / 组件 / 页面）
export type Obj = { id: string; kind: string; title: string; created_at: string }
export type Theory = { id: string; name: string; layer: number }
export type OutlineEntry = { id: string; concept_id: string | null; group_name: string | null; concept_name: string | null }
export type Relation = { id: string; type_key: string; from_id: string; to_id: string; from_title: string; to_title: string; forward_name?: string; inverse_name?: string; note?: string }
export type Ev = { id: string; action: string; title: string; occurred_at: string; subject_id: string }

export const api = async (path: string, init?: RequestInit) => {
  const r = await fetch(path, { headers: { 'Content-Type': 'application/json' }, ...init })
  if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || r.statusText)
  return r.json()
}
export const cmdId = () => crypto.randomUUID()
export const cmd = (path: string, body: any) =>
  api(path, { method: 'POST', body: JSON.stringify({ command_id: cmdId(), ...body }) })
