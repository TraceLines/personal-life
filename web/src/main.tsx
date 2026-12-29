import React, { useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import './style.css'

type Obj = { id: string; kind: string; title: string; created_at: string }
type Ev = { id: string; action: string; title: string; occurred_at: string; subject_id: string }

const api = async (path: string, init?: RequestInit) => {
  const r = await fetch(path, { headers: { 'Content-Type': 'application/json' }, ...init })
  if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || r.statusText)
  return r.json()
}
const cmdId = () => crypto.randomUUID()

function App() {
  const [authed, setAuthed] = useState<boolean | null>(null)
  const [password, setPassword] = useState('')
  const [view, setView] = useState<'concepts' | 'inbox' | 'events'>('concepts')
  const [objects, setObjects] = useState<Obj[]>([])
  const [events, setEvents] = useState<Ev[]>([])
  const [input, setInput] = useState('')
  const [selected, setSelected] = useState<Obj | null>(null)
  const [error, setError] = useState('')

  const load = async () => {
    const kind = view === 'concepts' ? 'concept' : view === 'inbox' ? 'inbox' : ''
    if (view === 'events') setEvents(await api('/api/events'))
    else setObjects(await api(`/api/objects?kind=${kind}`))
  }
  useEffect(() => { api('/api/me').then(() => setAuthed(true)).catch(() => setAuthed(false)) }, [])
  useEffect(() => { if (authed) load().catch(e => setError(e.message)) }, [authed, view])

  if (authed === null) return <div className="center">加载中…</div>
  if (!authed) return (
    <div className="center">
      <form className="login" onSubmit={async e => {
        e.preventDefault()
        try { await api('/api/login', { method: 'POST', body: JSON.stringify({ password }) }); setAuthed(true) }
        catch (err: any) { setError(err.message) }
      }}>
        <h1>Personal Life</h1>
        <input type="password" placeholder="密码" value={password} autoFocus
               onChange={e => setPassword(e.target.value)} />
        <button>进入</button>
        {error && <p className="error">{error}</p>}
      </form>
    </div>
  )

  const submit = async () => {
    const text = input.trim(); if (!text) return
    const path = view === 'inbox' ? '/api/commands/create-inbox' : '/api/commands/create-concept'
    const body = view === 'inbox'
      ? { command_id: cmdId(), text } : { command_id: cmdId(), name: text }
    try { await api(path, { method: 'POST', body: JSON.stringify(body) }); setInput(''); await load() }
    catch (e: any) { setError(e.message) }
  }

  const nav = [
    ['concepts', '🧠 认识 · 概念'], ['inbox', '📥 收集箱'], ['events', '🕘 时间线'],
  ] as const

  return (
    <div className="layout">
      <aside>
        <div className="brand">Personal Life</div>
        {nav.map(([k, label]) => (
          <button key={k} className={view === k ? 'nav active' : 'nav'}
                  onClick={() => { setView(k); setSelected(null) }}>{label}</button>
        ))}
        <div className="spacer" />
        <a className="nav" href="/api/export">⬇ 导出数据</a>
      </aside>
      <main>
        {error && <p className="error">{error}</p>}
        {view !== 'events' && (
          <div className="create">
            <input value={input} onChange={e => setInput(e.target.value)}
              placeholder={view === 'inbox' ? '提出一个问题，回车保存' : '输入概念名称，回车创建'}
              onKeyDown={e => e.key === 'Enter' && submit()} />
          </div>
        )}
        {view === 'events' ? (
          <div className="list">
            {events.map(ev => (
              <div key={ev.id} className="row">
                <span className="dot" />
                <span className="row-title">{ev.title}</span>
                <span className="muted">{ev.action} · {new Date(ev.occurred_at).toLocaleString('zh-CN')}</span>
              </div>
            ))}
            {events.length === 0 && <p className="muted empty">还没有痕迹。创建第一个概念，事件会自动出现在这里。</p>}
          </div>
        ) : (
          <div className="list">
            {objects.map(o => (
              <div key={o.id} className="row clickable" onClick={() => setSelected(o)}>
                <span>{view === 'inbox' ? '❓' : '📄'}</span>
                <span className="row-title">{o.title}</span>
                <span className="muted">{new Date(o.created_at).toLocaleDateString('zh-CN')}</span>
              </div>
            ))}
            {objects.length === 0 && <p className="muted empty">空空如也，从上面输入框开始。</p>}
          </div>
        )}
        {selected && (
          <section className="detail">
            <h2>{selected.title}</h2>
            <p className="muted">ID：{selected.id}</p>
            <p className="muted">创建于 {new Date(selected.created_at).toLocaleString('zh-CN')}</p>
            <p className="muted">正文、关系与视角将在后续工作包中长出来。</p>
          </section>
        )}
      </main>
    </div>
  )
}

createRoot(document.getElementById('root')!).render(<React.StrictMode><App /></React.StrictMode>)
