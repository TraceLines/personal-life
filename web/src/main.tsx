import React, { useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import './style.css'

import { api, cmdId, Obj, Theory, OutlineEntry, Relation, Ev } from './api'

function App() {
  const [authed, setAuthed] = useState<boolean | null>(null)
  const [password, setPassword] = useState('')
  const [view, setView] = useState<'concepts' | 'theories' | 'books' | 'projects' | 'decision' | 'risk' | 'constraint' | 'plans' | 'documents' | 'search' | 'all' | 'inbox' | 'calendar' | 'events'>('concepts')
  const [objects, setObjects] = useState<Obj[]>([])
  const [events, setEvents] = useState<Ev[]>([])
  const [input, setInput] = useState('')
  const [selected, setSelected] = useState<Obj | null>(null)
  const [theories, setTheories] = useState<Theory[]>([])
  const [outline, setOutline] = useState<OutlineEntry[]>([])
  const [comments, setComments] = useState<any[]>([])
  const [mastery, setMastery] = useState<any>(null)
  const [relations, setRelations] = useState<Relation[]>([])
  const [commentInput, setCommentInput] = useState('')
  const [focus, setFocus] = useState<any>(null)
  const [cal, setCal] = useState<any>(null)
  const [detail, setDetail] = useState<any>(null)
  const [stats, setStats] = useState<any>(null)
  const [timelineKind, setTimelineKind] = useState('decision')
  const [docs, setDocs] = useState<any[]>([])
  const [docContent, setDocContent] = useState('')
  const [searchResults, setSearchResults] = useState<any>(null)
  const [savedViews, setSavedViews] = useState<any>(null)
  const [detailInput, setDetailInput] = useState('')
  const openDetail = async (o: Obj) => {
    setSelected(o)
    if (o.kind === 'book') setDetail(await api(`/api/books/${o.id}`))
    else if (o.kind === 'project') setDetail(await api(`/api/projects/${o.id}`))
    else if (['decision','risk','constraint'].includes(o.kind)) {
      const tl = await api(`/api/timeline/${o.id}`)
      if (o.kind === 'constraint') tl.applicability = (await api(`/api/applicability?constraint=${o.id}`)).applicability
      setDetail(tl)
    }
    else if (o.kind === 'reading_plan') setDetail(await api(`/api/plans/${o.id}`))
    else setDetail(null)
  }
  const detailCmd = async (path: string, body: any) => {
    await api(path, { method: 'POST', body: JSON.stringify({ command_id: cmdId(), ...body }) })
    if (selected) await openDetail(selected)
  }
  useEffect(() => {
    if (view !== 'calendar') return
    const now = new Date(); const monday = new Date(now)
    monday.setDate(now.getDate() - ((now.getDay() + 6) % 7)); monday.setHours(0,0,0,0)
    const end = new Date(monday); end.setDate(monday.getDate() + 7)
    api(`/api/calendar?from=${encodeURIComponent(monday.toISOString())}&to=${encodeURIComponent(end.toISOString())}`)
      .then(setCal)
    api(`/api/focus/stats?from=${encodeURIComponent(monday.toISOString())}&to=${encodeURIComponent(end.toISOString())}`)
      .then(setStats)
  }, [view])
  const [tick, setTick] = useState(0)
  const loadFocus = async () => setFocus(await api('/api/focus/current'))
  useEffect(() => { if (authed) { loadFocus(); const t = setInterval(() => setTick(x => x + 1), 1000); return () => clearInterval(t) } }, [authed])
  const focusCmd = async (path: string, extra: any = {}) => {
    await api(path, { method: 'POST', body: JSON.stringify({ command_id: cmdId(), ...extra }) })
    await loadFocus()
  }
  const focusElapsed = () => {
    if (!focus?.session_id) return ''
    let secs = focus.confirmed_seconds || 0
    if (focus.status === 'running' && focus.block_start)
      secs += (Date.now() - new Date(focus.block_start).getTime()) / 1000
    const m = Math.floor(secs / 60), sec = Math.floor(secs % 60)
    return `${String(m).padStart(2, '0')}:${String(sec).padStart(2, '0')}`
  }
  const [error, setError] = useState('')

  const load = async () => {
    const kind = view === 'concepts' ? 'concept' : view === 'inbox' ? 'inbox' : view === 'books' ? 'book' : view === 'projects' ? 'project' : ['decision','risk','constraint'].includes(view) ? view : view === 'plans' ? 'reading_plan' : ''
    if (view === 'events') setEvents(await api('/api/events'))
    else if (view === 'theories') setTheories(await api('/api/theories'))
    else if (view === 'documents') setDocs(await api('/api/documents'))
    else if (view === 'all') { setObjects(await api('/api/objects')); setSavedViews(await api('/api/views')) }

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
    if (view === 'all') {
      await api('/api/commands/create-view', { method: 'POST',
        body: JSON.stringify({ command_id: cmdId(), name: text, filter: {} }) })
      setInput(''); setSavedViews(await api('/api/views')); return
    }
    if (view === 'search') {
      setSearchResults(await api(`/api/search?q=${encodeURIComponent(text)}`)); return
    }
    if (view === 'documents') {
      await api('/api/commands/create-document', { method: 'POST',
        body: JSON.stringify({ command_id: cmdId(), title: text, content: '' }) })
      setInput(''); await load(); return
    }
    const path = view === 'inbox' ? '/api/commands/create-inbox'
      : view === 'theories' ? '/api/commands/create-theory'
      : view === 'books' ? '/api/commands/create-book'
      : view === 'projects' ? '/api/commands/create-project'
      : ['decision','risk','constraint'].includes(view) ? '/api/commands/create-timeline-object'
      : view === 'plans' ? '/api/commands/create-reading-plan' : '/api/commands/create-concept'
    const body = view === 'inbox' ? { command_id: cmdId(), text }
      : view === 'theories' ? { command_id: cmdId(), name: text, layer: 1 }
      : view === 'books' ? { command_id: cmdId(), title: text }
      : view === 'projects' ? { command_id: cmdId(), name: text }
      : ['decision','risk','constraint'].includes(view) ? { command_id: cmdId(), kind: view, title: text }
      : view === 'plans' ? { command_id: cmdId(), name: text }
      : { command_id: cmdId(), name: text }
    try { await api(path, { method: 'POST', body: JSON.stringify(body) }); setInput(''); await load() }
    catch (e: any) { setError(e.message) }
  }

  const nav = [
    ['concepts', '🧠 认识 · 概念'], ['theories', '📚 理论体系'], ['books', '📖 阅读'], ['projects', '⚔️ 做事 · 项目'], ['decision', '🧭 决策库'], ['risk', '⚠️ 风险库'], ['constraint', '⛓ 约束库'], ['plans', '🗓 阅读计划'], ['documents', '📝 文稿'], ['search', '🔍 搜索'], ['all', '🗂 全部对象'],
    ['inbox', '📥 收集箱'], ['events', '🕘 时间线'],
  ] as const
  const openConcept = async (o: Obj) => {
    setSelected(o)
    const d = await api(`/api/concepts/${o.id}/comments`)
    setComments(d.comments); setMastery(d.mastery)
    setRelations(await api(`/api/relations?object=${o.id}`))
  }

  return (
    <div className="layout">
      <aside>
        <div className="brand">Personal Life</div>
        {nav.map(([k, label]) => (
          <button key={k} className={view === k ? 'nav active' : 'nav'}
                  onClick={() => { setView(k); setSelected(null) }}>{label}</button>
        ))}
        <div className="focus-box">
          {focus?.session_id ? (
            <>
              <div className="focus-title">{focus.target_title || '独立专注'}</div>
              <div className="focus-time">{focusElapsed()}{tick ? '' : ''}</div>
              <div className="focus-actions">
                {focus.status === 'running'
                  ? <button className="chip" onClick={() => focusCmd('/api/commands/focus-pause', { session_id: focus.session_id })}>暂停</button>
                  : <button className="chip" onClick={() => focusCmd('/api/commands/focus-resume', { session_id: focus.session_id })}>恢复</button>}
                <button className="chip" onClick={() => focusCmd('/api/commands/focus-end', { session_id: focus.session_id })}>结束</button>
              </div>
            </>
          ) : (
            <button className="nav" onClick={() => focusCmd('/api/commands/focus-start')}>
              ▶ 开始专注
            </button>
          )}
        </div>
        <div className="spacer" />
        <a className="nav" href="/api/export">⬇ 导出数据</a>
      </aside>
      <main>
        {error && <p className="error">{error}</p>}
        {view !== 'events' && view !== 'calendar' && (
          <>
          <div className="create">
            <input value={input} onChange={e => setInput(e.target.value)}
              placeholder={view === 'inbox' ? '提出一个问题，回车保存'
                : view === 'theories' ? '输入理论名称，回车创建（默认第一层）'
                : view === 'books' ? '输入书名，回车加入书架'
                : view === 'projects' ? '输入项目名称，回车创建'
                : view === 'decision' ? '一句话建立决策，回车保存'
                : view === 'risk' ? '一句话建立风险，回车保存'
                : view === 'constraint' ? '一句话建立约束，回车保存'
                : view === 'plans' ? '输入阅读计划名称，回车创建'
                : view === 'documents' ? '输入文稿标题，回车创建'
                : view === 'search' ? '输入关键词，回车搜索'
                : view === 'all' ? '输入视角名称，回车保存当前筛选'
                : '输入概念名称，回车创建'}
              onKeyDown={e => e.key === 'Enter' && submit()} />
          </div>
          </>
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
        ) : view === 'theories' ? (
          <div className="list">
            {[1, 2, 3].map(layer => (
              <div key={layer}>
                <p className="muted">第{['一', '二', '三'][layer - 1]}层</p>
                {theories.filter(t => t.layer === layer).map(t => (
                  <div key={t.id} className="row clickable" onClick={async () => {
                    setSelected({ id: t.id, kind: 'theory', title: t.name, created_at: '' })
                    setOutline(await api(`/api/theories/${t.id}/outline`))
                  }}>
                    <span>📚</span><span className="row-title">{t.name}</span>
                  </div>
                ))}
              </div>
            ))}
            {theories.length === 0 && <p className="muted empty">还没有理论，从上面输入框开始，比如「逻辑学」。</p>}
          </div>
        ) : view === 'documents' ? (
          <div className="list">
            {docs.map(d => (
              <div key={d.id} className="row clickable" onClick={async () => {
                const doc = await api(`/api/documents/${d.id}`)
                setSelected({ id: d.id, kind: 'document', title: d.locator, created_at: d.updated_at })
                setDetail(doc); setDocContent(doc.content || '')
              }}>
                <span>📝</span><span className="row-title">{d.locator}</span>
                <span className="muted">{d.availability}</span>
              </div>
            ))}
            {docs.length === 0 && <p className="muted empty">还没有文稿，从上面输入框创建。</p>}
          </div>
        ) : view === 'search' ? (
          <div className="list">
            {Array.isArray(searchResults) && searchResults.map((o: any) => (
              <div key={o.id} className="row"><span>{o.kind === 'document' ? '📝' : '📄'}</span>
                <span className="row-title">{o.title}</span><span className="muted">{o.kind}</span></div>
            ))}
            {Array.isArray(searchResults) && searchResults.length === 0 &&
              <p className="muted empty">没有找到。</p>}
            {!searchResults && <p className="muted empty">搜索概念、理论、问题与文稿正文。</p>}
          </div>
        ) : (
          <div className="list">
            {view === 'all' && savedViews?.views?.map((v: any) => (
              <button key={v.id} className="chip" onClick={async () => {
                const r = await api(`/api/views/${v.id}/run`)
                setObjects(r.items.map((i: any) => ({ ...i, created_at: new Date().toISOString() })))
              }}>{v.name}</button>
            ))}
            {objects.map(o => (
              <div key={o.id} className="row clickable"
                   onClick={() => view === 'concepts' ? openConcept(o) : openDetail(o)}>
                {view === 'inbox' && (
                  <button className="chip" onClick={async e => {
                    e.stopPropagation()
                    await api('/api/commands/toggle-inbox', { method: 'POST',
                      body: JSON.stringify({ command_id: cmdId(), object_id: o.id }) })
                    load()
                  }}>✓</button>
                )}
                <span>{view === 'inbox' ? '❓' : view === 'books' ? '📖' : view === 'projects' ? '⚔️' : view === 'decision' ? '🧭' : view === 'risk' ? '⚠️' : view === 'constraint' ? '⛓' : view === 'plans' ? '🗓' : '📄'}</span>
                <span className="row-title">{o.title}</span>
                <span className="muted">{view === 'all' ? o.kind + ' · ' : ''}{new Date(o.created_at).toLocaleDateString('zh-CN')}</span>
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
            {selected.kind === 'theory' && (
              <div>
                <p className="muted">大纲（{outline.length} 项）</p>
                {outline.map(e => (
                  <div key={e.id} className="row">
                    <span>{e.group_name ? '▸' : '📄'}</span>
                    <span className="row-title">{e.group_name || e.concept_name}</span>
                  </div>
                ))}
                {outline.length === 0 && <p className="muted">大纲为空。</p>}
                <input placeholder="输入已存在的概念名，回车加入大纲" onKeyDown={async e => {
                  if (e.key !== 'Enter') return
                  const v = (e.target as HTMLInputElement).value.trim(); if (!v) return
                  const all = await api('/api/objects?kind=concept')
                  const target = all.find((o: any) => o.title === v)
                  if (!target) { setError('找不到该概念'); return }
                  await api('/api/commands/add-outline-entry', { method: 'POST',
                    body: JSON.stringify({ command_id: cmdId(), theory_id: selected.id,
                      concept_id: target.id }) })
                  setOutline(await api(`/api/theories/${selected.id}/outline`))
                }} />
              </div>
            )}
            {selected.kind === 'concept' && (
              <div>
                <p className="muted">掌握程度：{mastery ? `${mastery.level} / 5` : '未评价'}
                  {[0,1,2,3,4,5].map(l => (
                    <button key={l} className="chip" onClick={async () => {
                      await api('/api/commands/set-mastery', { method: 'POST',
                        body: JSON.stringify({ command_id: cmdId(), concept_id: selected.id, level: l }) })
                      openConcept(selected)
                    }}>{l}</button>
                  ))}
                </p>
                <p className="muted">关系（{relations.length}）</p>
                {relations.map(r => (
                  <div key={r.id} className="row">
                    <span className="row-title">{r.from_title} —{r.type_key}→ {r.to_title}</span>
                  </div>
                ))}
                <p className="muted">建立关系：输入目标概念名（需已存在）</p>
                <input placeholder="目标概念名，回车建立 requires 关系" onKeyDown={async e => {
                  if (e.key !== 'Enter') return
                  const v = (e.target as HTMLInputElement).value.trim(); if (!v) return
                  const all = await api('/api/objects?kind=concept')
                  const target = all.find((o: any) => o.title === v)
                  if (!target) { setError('找不到该概念'); return }
                  await api('/api/commands/create-relation', { method: 'POST',
                    body: JSON.stringify({ command_id: cmdId(), type_key: 'requires',
                      from_id: selected.id, to_id: target.id }) })
                  openConcept(selected)
                }} />
                <p className="muted">我的理解（私人）</p>
                {comments.map(c => (
                  <div key={c.id} className="comment">{c.text}
                    <span className="muted"> {new Date(c.created_at).toLocaleDateString('zh-CN')}</span>
                  </div>
                ))}
                <input value={commentInput} onChange={e => setCommentInput(e.target.value)}
                  placeholder="写下此刻的理解，回车保存"
                  onKeyDown={async e => {
                    if (e.key !== 'Enter' || !commentInput.trim()) return
                    await api('/api/commands/add-comment', { method: 'POST',
                      body: JSON.stringify({ command_id: cmdId(), concept_id: selected.id, text: commentInput }) })
                    setCommentInput(''); openConcept(selected)
                  }} />
              </div>
            )}
            {selected.kind === 'book' && detail && (
              <div>
                <p className="muted">电子扉页 · 阅读经历（{detail.readings.length}）</p>
                {detail.readings.map((r: any, i: number) => (
                  <div key={r.id} className="row">
                    <span className="row-title">第{i + 1}次阅读 · {{reading:'阅读中',completed:'已完成',shelved:'已搁置',abandoned:'已放弃',browsed:'已浏览'}[r.status as string] || r.status}</span>
                    <span className="muted">{new Date(r.started_at).toLocaleDateString('zh-CN')}
                      {r.ended_at ? ` → ${new Date(r.ended_at).toLocaleDateString('zh-CN')}` : ''}</span>
                    {r.status === 'reading' && ['completed','shelved','abandoned','browsed'].map(o => (
                      <button key={o} className="chip" onClick={() =>
                        detailCmd('/api/commands/finish-reading', { reading_id: r.id, outcome: o })}>
                        {{completed:'完成',shelved:'搁置',abandoned:'放弃',browsed:'浏览'}[o]}
                      </button>))}
                  </div>
                ))}
                {!detail.readings.some((r: any) => r.status === 'reading') && (
                  <button className="chip" onClick={() =>
                    detailCmd('/api/commands/start-reading', { book_id: selected.id })}>
                    {detail.readings.length ? '再次阅读' : '开始阅读'}
                  </button>)}
                <p className="muted">扉页短评与回响</p>
                {detail.reflections.map((r: any) => (
                  <div key={r.id} className="comment">{r.content}
                    <span className="muted"> {new Date(r.written_at).toLocaleDateString('zh-CN')}</span></div>
                ))}
                <input value={detailInput} onChange={e => setDetailInput(e.target.value)}
                  placeholder="写一句此刻的理解，回车留作扉页短评"
                  onKeyDown={async e => {
                    if (e.key !== 'Enter' || !detailInput.trim()) return
                    await detailCmd('/api/commands/add-reflection', { book_id: selected.id, content: detailInput })
                    setDetailInput('')
                  }} />
                <p className="muted">原文摘录（{detail.excerpts.length}）</p>
                <input placeholder="摘录原文，回车保存" onKeyDown={async e => {
                  if (e.key !== 'Enter') return
                  const v = (e.target as HTMLInputElement).value.trim(); if (!v) return
                  await detailCmd('/api/commands/add-excerpt', { book_id: selected.id, text: v })
                }} />
                {detail.excerpts.map((x: any) => (
                  <div key={x.id} className="comment">「{x.text}」
                    {x.locator && <span className="muted"> {x.locator}</span>}</div>
                ))}
              </div>
            )}
            {selected.kind === 'project' && detail && (
              <div>
                {detail.delivery_condition && <p className="muted">交付条件：{detail.delivery_condition}</p>}
                <p className="muted">任务（{detail.tasks.length}）</p>
                {detail.tasks.map((t: any) => (
                  <div key={t.id} className="row">
                    <button className="chip" onClick={() =>
                      detailCmd('/api/commands/set-task-status',
                        { task_id: t.id, status: t.status === 'done' ? 'todo' : 'done' })}>
                      {t.status === 'done' ? '☑' : '☐'}
                    </button>
                    <span className="row-title" style={t.status === 'done' ? {textDecoration:'line-through',color:'#9b9a97'} : {}}>{t.title}</span>
                    <button className="chip" onClick={() =>
                      detailCmd('/api/commands/promote-task', { task_id: t.id })}>提升为子项目</button>
                  </div>
                ))}
                <input value={detailInput} onChange={e => setDetailInput(e.target.value)}
                  placeholder="新任务，回车添加"
                  onKeyDown={async e => {
                    if (e.key !== 'Enter' || !detailInput.trim()) return
                    await detailCmd('/api/commands/create-task', { project_id: selected.id, title: detailInput })
                    setDetailInput('')
                  }} />
              </div>
            )}
            {selected.kind === 'reading_plan' && detail && (
              <div>
                <p className="muted">收录书籍（{detail.entries.length}）</p>
                {detail.entries.map((e: any) => (
                  <div key={e.book_id} className="row">
                    <span>📖</span><span className="row-title">{e.title}</span>
                    <span className="muted">{e.latest_status || '未开始'}</span>
                  </div>
                ))}
                <input placeholder="输入已存在的书名，回车收录" onKeyDown={async e => {
                  if (e.key !== 'Enter') return
                  const v = (e.target as HTMLInputElement).value.trim(); if (!v) return
                  const all = await api('/api/objects?kind=book')
                  const book = all.find((o: any) => o.title === v)
                  if (!book) { setError('找不到该书'); return }
                  await detailCmd('/api/commands/add-plan-entry', { plan_id: selected.id, book_id: book.id })
                }} />
              </div>
            )}
            {selected.kind === 'constraint' && detail?.applicability && (
              <div>
                <p className="muted">适用对象</p>
                {detail.applicability.map((a: any) => (
                  <div key={a.id} className="row">
                    <span className="row-title">{a.target_title}</span>
                    <span className="muted">{a.valid_until ? '已结束适用' : '适用中'}</span>
                    {!a.valid_until && (
                      <button className="chip" onClick={() =>
                        detailCmd('/api/commands/end-applicability',
                          { constraint_id: selected.id, applies_to: a.applies_to })}>结束适用</button>
                    )}
                  </div>
                ))}
                <input placeholder="输入项目名，回车设为适用对象" onKeyDown={async e => {
                  if (e.key !== 'Enter') return
                  const v = (e.target as HTMLInputElement).value.trim(); if (!v) return
                  const all = await api('/api/objects?kind=project')
                  const proj = all.find((o: any) => o.title === v)
                  if (!proj) { setError('找不到该项目'); return }
                  await detailCmd('/api/commands/add-applicability',
                    { constraint_id: selected.id, applies_to: proj.id })
                }} />
              </div>
            )}
            {['decision','risk','constraint'].includes(selected.kind) && detail && (
              <div>
                <p className="muted">时间轴（只追加，不改写）</p>
                {detail.entries.map((e: any) => (
                  <div key={e.id} className="comment">{e.text}
                    <span className="muted"> {e.entry_kind} · {new Date(e.occurred_at).toLocaleString('zh-CN')}</span></div>
                ))}
                <input value={detailInput} onChange={e => setDetailInput(e.target.value)}
                  placeholder="追加思考 / 结果 / 改判，回车保存"
                  onKeyDown={async e => {
                    if (e.key !== 'Enter' || !detailInput.trim()) return
                    await detailCmd('/api/commands/append-timeline', { owner_id: selected.id, text: detailInput })
                    setDetailInput('')
                  }} />
              </div>
            )}
            {selected.kind === 'document' && detail && (
              <div>
                {detail.externally_modified && <p className="error">文稿已被外部修改，保存前请确认。</p>}
                <textarea value={docContent} onChange={e => setDocContent(e.target.value)}
                  rows={16} style={{width:'100%',fontFamily:'inherit'}} />
                <button className="chip" onClick={async () => {
                  await api('/api/commands/update-document', { method: 'POST',
                    body: JSON.stringify({ command_id: cmdId(), document_id: selected.id,
                      content: docContent }) })
                  const doc = await api(`/api/documents/${selected.id}`)
                  setDetail(doc); setDocContent(doc.content || '')
                }}>保存</button>
              </div>
            )}
            <p>
              <button className="chip" onClick={async () => {
                await api('/api/commands/archive-object', { method: 'POST',
                  body: JSON.stringify({ command_id: cmdId(), object_id: selected.id }) })
                setSelected(null); load()
              }}>归档</button>
            </p>
          </section>
        )}
      </main>
    </div>
  )
}

createRoot(document.getElementById('root')!).render(<React.StrictMode><App /></React.StrictMode>)
