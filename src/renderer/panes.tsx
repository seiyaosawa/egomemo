import { captureEditorFocus } from './editor-focus'
import { translateKnown } from '../shared/localization'
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState, type DragEvent, type PointerEvent, type ReactNode } from 'react'
import { ArrowDownToLine, Code2, Columns2, Ellipsis, Eye, EyeOff, FilePlus2, GitBranch, Link2, Maximize2, Minimize2, PanelRightOpen, Type,
  Rows2, Search, Terminal as TerminalIcon, X } from 'lucide-react'
import type { PaneEdge } from '../shared/layout'
import { basename, fileType, isText, MAX_PANES, type DocumentState, type Layout, type Mode, type Pane, type Settings, type WorkspaceTab } from '../shared/model'
import { mermaidFence } from '../shared/markdown'
import { api } from './api'
import { language, msg, activeTab, attempt, divider, dockPane, endPane, exportCopy, exportFiles, insert, loadDoc, modeFor, movePaneToTab,
  moveWindow, newNote, openPath, paneTitle, selectPane, split, terminal, toast, togglePreview, ui, useApp, zoomPane } from './store'
import { Button, FileIcon, IconButton, Unavailable } from './ui'
import { Diagram, MarkdownView } from './markdown-view'
import { SourceEditor } from './source'
import { passageCopyEvent } from '../shared/note-links'
import { mermaidInsertEvent, selectionEvent } from './scroll'

const RichEditor = lazy(() => import('./rich').then(module => ({ default: module.RichEditor })))
const TerminalView = lazy(() => import('./viewers/terminal'))
const PdfViewer = lazy(() => import('./viewers/pdf'))
const ImageViewer = lazy(() => import('./viewers/media').then(module => ({ default: module.ImageViewer })))
const HtmlViewer = lazy(() => import('./viewers/media').then(module => ({ default: module.HtmlViewer })))
const StructureViewer = lazy(() => import('./viewers/structured').then(module => ({ default: module.StructureViewer })))
const CsvViewer = lazy(() => import('./viewers/structured').then(module => ({ default: module.CsvViewer })))
const dragPane = 'application/x-egomemo-pane'
type PaneDrag = { id: string; restore: ReturnType<typeof captureEditorFocus>; dropped: boolean }
function dropEdge(event: DragEvent<HTMLElement>): PaneEdge | 'center' {
  const rect = event.currentTarget.getBoundingClientRect()
  const x = event.clientX - rect.left
  const y = event.clientY - rect.top
  const bandX = Math.min(64, rect.width * 0.23)
  const bandY = Math.min(64, rect.height * 0.23)
  const edges: [PaneEdge, number][] = [['left', x / bandX], ['right', (rect.width - x) / bandX],
    ['top', y / bandY], ['bottom', (rect.height - y) / bandY]]
  const nearest = edges.reduce((best, edge) => edge[1] < best[1] ? edge : best)
  return nearest[1] < 1 ? nearest[0] : 'center'
}
function EmptyPane() {
  const { recent } = useApp(state => state.model!)
  return <div className="empty-pane">
    <div className="empty-inner"><div className="empty-icon"><Code2 size={25} strokeWidth={1.55} /></div>
      <h2>Empty Pane</h2>
      <p>Drop a file here to import it.</p>
      <div className="empty-actions">
        <Button className="primary" onClick={() => attempt(newNote())}><FilePlus2 size={15} />New Note<kbd>⌘N</kbd></Button>
        <Button onClick={() => ui.palette('files')}><Search size={15} />Find Files<kbd>⌘P</kbd></Button>
        <Button onClick={() => attempt(terminal())}><TerminalIcon size={15} />Open Terminal</Button>
      </div>
      {recent.length > 0 && <div className="empty-recent"><h3>Recent Files</h3>
        {recent.slice(0, 4).map(path => <Button key={path} title={path} onClick={() => attempt(openPath(path))}><FileIcon path={path} />{basename(path)}</Button>)}
      </div>}
    </div>
  </div>
}
function ErrorPane({ path, retry, error }: { path: string; retry: () => void; error: string }) {
  return <Unavailable title="Unable to open this file" detail={error}>
    <Button onClick={retry}>Reload</Button><Button onClick={() => ui.palette('files')}>Find Another File</Button>
    <small title={path}>{basename(path)}</small>
  </Unavailable>
}
function modesFor(path: string): [Mode, string][] {
  const type = fileType(path)
  if (type === 'markdown') return [['source', msg('ソース')], ['rich', msg('リッチテキスト')], ['preview', msg('プレビュー')]]
  if (['json', 'yaml', 'csv'].includes(type)) return [['source', msg('ソース')], ['structure', type === 'csv' ? msg('テーブル') : msg('ツリー')]]
  if (['svg', 'mermaid'].includes(type)) return [['source', msg('ソース')], ['preview', msg('プレビュー')]]
  return []
}
function MarkdownEditors({ pane, document, settings, group, mode, preview }: {
  pane: Pane; document: DocumentState; settings: Settings; group: string | null; mode: Mode; preview: ReactNode;
}) {
  const [visited, setVisited] = useState({ source: false, rich: false })
  useEffect(() => {
    if (mode === 'source' || mode === 'rich') setVisited(previous => previous[mode] ? previous : { ...previous, [mode]: true })
  }, [mode])
  return <>
    {(visited.source || mode === 'source') && <div className="editor-surface" hidden={mode !== 'source'}>
      <SourceEditor pane={pane} document={document} settings={settings} group={group} visible={mode === 'source'} />
    </div>}
    {(visited.rich || mode === 'rich') && <div className="editor-surface" hidden={mode !== 'rich'}>
      <RichEditor pane={pane} document={document} settings={settings} group={group} visible={mode === 'rich'} />
    </div>}
    {mode === 'preview' && preview}
  </>
}
function FilePane({ pane, settings, group, dark }: {
  pane: Pane & { content: Extract<Pane['content'], { kind: 'file' }> }; settings: Settings; group: string | null; dark: boolean;
}) {
  const { path, mode, block } = pane.content
  const doc = useApp(state => state.documents[path])
  const [retry, setRetry] = useState(0)
  const [error, setError] = useState('')
  useEffect(() => {
    if (!isText(path)) return
    let active = true
    setError('')
    void loadDoc(path).catch(error => { if (active) setError(error.message.replace(/^.*Error: /, '')) })
    return () => { active = false }
  }, [path, retry])
  const type = fileType(path)
  if (type === 'unsupported') return <Unavailable title="Open this format in an external app" detail={basename(path)}>
    <Button onClick={() => attempt(api.request('openDefault', { path }))}>Open in Default App</Button>
    <Button onClick={() => attempt(api.request('showFile', { path }))}>{msg('Finderで表示')}</Button>
  </Unavailable>
  if (type === 'html') return <HtmlViewer key={path} path={path} />
  if (type === 'pdf') return <PdfViewer path={path} pane={pane} />
  if (type === 'image' || (type === 'svg' && mode === 'preview')) return <ImageViewer path={path} pane={pane} />
  if (error) return <ErrorPane path={path} retry={() => setRetry(value => value + 1)} error={error} />
  if (!doc) return <div className="loading">Loading file…</div>
  async function resolve(choice: 'reload' | 'keep' | 'save-as') {
    const result = await api.request('resolve', { path, choice })
    if (result?.exported) toast('Saved a copy.', result.path)
    if (choice === 'keep') toast(msg('現在の編集内容を復旧データに保持します'))
  }
  const openDiagram = (line: number) => {
    const content = { kind: 'file' as const, path, mode: 'preview' as const, block: line }
    if (!split(pane.id, 'right', content)) attempt(insert(content, 'tab'))
  }
  let body: ReactNode
  if (type === 'markdown') {
    const diagram = mode === 'preview' ? mermaidFence(doc.content, block) : undefined
    const name = block === undefined ? basename(path).replace(/\.[^.]+$/, '') : basename(path)
    const preview = diagram ? <Diagram standalone source={diagram.value} dark={dark} name={name} />
      : block !== undefined ? <Unavailable title="Mermaid block not found" />
        : <MarkdownView path={path} source={doc.content} dark={dark} id={pane.id} group={group}
          scroll={pane.view.scroll ?? 0} openDiagram={openDiagram} />
    body = <MarkdownEditors pane={pane} document={doc} settings={settings} group={group} mode={mode} preview={preview} />
  } else if (type === 'mermaid' && mode === 'preview') {
    body = <Diagram standalone source={doc.content} dark={dark} name={basename(path)} />
  } else if (mode === 'structure' && type === 'csv') body = <CsvViewer source={doc.content} pane={pane} />
  else if (mode === 'structure' && (type === 'json' || type === 'yaml')) body = <StructureViewer source={doc.content} pane={pane} yaml={type === 'yaml'} />
  else body = <SourceEditor pane={pane} document={doc} settings={settings} group={group} />
  return <div className="file-pane-content">
    {(doc.external || doc.status === 'error') && <div className="conflict-bar" role="alert">
      <span>{doc.external === 'missing' ? 'This note was moved or deleted on disk'
        : doc.external ? 'This note changed on disk while you were editing' : 'Unable to save'}{doc.message && ' · ' + translateKnown(language(), doc.message)}</span>
      {doc.external && doc.external !== 'missing' && <Button onClick={() => attempt(resolve('reload'))}>Reload from disk</Button>}
      {doc.external && <Button onClick={() => attempt(resolve('keep'))}>Keep my edits</Button>}
      <Button onClick={() => attempt(resolve('save-as'))}>Save a copy</Button>
    </div>}
    {body}
  </div>
}
type Rect = { left: number; top: number; width: number; height: number }
function PanePanel({ pane, tab, settings, rect, hidden, dark, drag }: {
  pane: Pane; tab: WorkspaceTab; settings: Settings; rect: Rect; hidden: boolean; dark: boolean; drag: { current: PaneDrag | null };
}) {
  const { id, content } = pane
  const path = content.kind === 'file' ? content.path : null
  const mode = content.kind === 'file' ? content.mode : null
  const doc = useApp(state => path ? state.documents[path] : undefined)
  const dirty = doc?.dirty
  const active = tab.active === id
  const maxed = tab.maximized === id
  const format = path ? fileType(path) : null
  const markdown = format === 'markdown'
  const eye = markdown || format === 'mermaid'
  const preview = mode === 'preview'
  const atLimit = tab.panes.length >= MAX_PANES
  const variants = path ? modesFor(path) : []
  const zoomLabel = maxed ? 'Restore Pane Size' : 'Maximize Pane'
  const pinSplit = (direction: 'right' | 'bottom', mode: Mode) => {
    if (path) split(id, direction, { kind: 'file', path, mode })
  }
  const group = markdown ? tab.id + ':' + path : null
  let body: ReactNode
  if (content.kind === 'empty') body = <EmptyPane />
  else if (content.kind === 'terminal') body = <TerminalView pane={pane} settings={settings} />
  else body = <FilePane key={content.path + ':' + content.block} pane={{ ...pane, content }} settings={settings} group={group} dark={dark} />
  function menuClick(event: React.MouseEvent<HTMLButtonElement>, run: () => void) {
    const details = event.currentTarget.closest('details')
    if (details) details.open = false
    run()
  }
  const disabledLabel = atLimit ? 'This tab already has five panes' : ''
  return <section className="pane" aria-label={paneTitle(pane)} data-pane-id={id} data-active-pane={active} style={rect} hidden={hidden}
    onPointerDownCapture={() => { if (!active) selectPane(id) }} onFocusCapture={() => { if (!active) selectPane(id) }}
    onDragOver={event => {
      const from = document.documentElement.dataset.paneDrag
      if (!event.dataTransfer.types.includes(dragPane) || !from || from === id || !tab.panes.some(pane => pane.id === from)) return
      event.preventDefault()
      event.dataTransfer.dropEffect = 'move'
      const previous = document.querySelector('[data-pane-drop]')
      if (previous !== event.currentTarget) previous?.removeAttribute('data-pane-drop')
      event.currentTarget.dataset.paneDrop = dropEdge(event)
    }}
    onDragLeave={event => {
      if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) {
        event.currentTarget.removeAttribute('data-pane-drop')
      }
    }}
    onDrop={event => {
      const other = event.dataTransfer.getData(dragPane)
      if (!other || other !== document.documentElement.dataset.paneDrag || other === id) return
      event.preventDefault()
      event.currentTarget.removeAttribute('data-pane-drop')
      dockPane(other, id, dropEdge(event))
      if (drag.current?.id === other) drag.current.dropped = true
    }}>
    <header className="pane-toolbar">
      <div className="pane-name" title={path ?? paneTitle(pane)} draggable
        onPointerDown={event => {
          if (event.button !== 0) return
          drag.current = { id, restore: captureEditorFocus(event.currentTarget.closest('.workspace-panes')), dropped: false }
        }}
        onDragStart={event => {
          event.dataTransfer.effectAllowed = 'move'
          event.dataTransfer.setData(dragPane, id)
          document.documentElement.dataset.paneDrag = id
        }}
        onDragEnd={() => {
          const completed = drag.current
          drag.current = null
          if (completed?.id === id && completed.dropped && completed.restore) {
            requestAnimationFrame(() => {
              if (drag.current) return
              const focused = completed.restore?.()
              if (focused) selectPane(focused)
            })
          }
          document.documentElement.removeAttribute('data-pane-drag')
          document.querySelectorAll('[data-pane-drop]').forEach(pane => pane.removeAttribute('data-pane-drop'))
        }}>
        {path ? <FileIcon path={path} /> : content.kind === 'terminal' ? <TerminalIcon size={15} /> : <PanelRightOpen size={15} />}
        <span className="truncate">{paneTitle(pane)}</span>{dirty && <span className="dirty-dot" aria-label={msg('未保存')} />}
      </div>
      {eye && <IconButton label="Toggle Preview" aria-pressed={preview}
        title={preview ? 'Preview on · Switch to editing' : 'Editing · Show preview'} onClick={() => attempt(togglePreview(id))}>
        {preview ? <Eye size={16} /> : <EyeOff size={16} />}
      </IconButton>}
      {markdown && <IconButton label="Toggle Markdown Source" aria-pressed={mode === 'source'}
        title={mode === 'source' ? 'Edit with Formatting' : 'Edit Markdown Source'} onClick={() => attempt(modeFor(id, mode === 'source' ? 'rich' : 'source'))}>
        {mode === 'source' ? <Type size={15} /> : <Code2 size={15} />}
      </IconButton>}
      {!eye && variants.length > 0 && <div className="mode-group" aria-label="View mode">
        {variants.map(([value]) => <Button key={value} className={mode === value ? 'mode-current' : ''}
          aria-pressed={mode === value} onClick={() => attempt(modeFor(id, value))}>
          {{ source: 'Source', rich: 'Rich Text', preview: 'Preview', structure: format === 'csv' ? 'Table' : 'Tree' }[value]}
        </Button>)}
      </div>}
      {markdown && <IconButton label="Copy Note Link" title="Copy a link to the selected text" disabled={!doc} onMouseDown={event => event.preventDefault()}
        onClick={() => window.dispatchEvent(new CustomEvent(passageCopyEvent, { detail: id }))}><Link2 size={15} /></IconButton>}
      {markdown && !preview && <IconButton label="Insert Mermaid Block" title="Insert Mermaid Block (⇧⌘M)"
        aria-keyshortcuts="Meta+Shift+M" disabled={!doc} onMouseDown={event => event.preventDefault()}
        onClick={() => window.dispatchEvent(new CustomEvent(mermaidInsertEvent, { detail: id }))}>
        <GitBranch size={15} />
      </IconButton>}
      <span className="flex-1" />
      {markdown && <Button className="md-export" onClick={() => attempt(exportFiles([path!]))}><ArrowDownToLine size={13} />Export .md</Button>}
      <div className="pane-actions">
        <IconButton label="Split Right" title={disabledLabel || 'Split Right'} disabled={atLimit} onClick={() => split(id, 'right')}><Columns2 size={14} /></IconButton>
        <IconButton label="Split Down" title={disabledLabel || 'Split Down'} disabled={atLimit} onClick={() => split(id, 'bottom')}><Rows2 size={14} /></IconButton>
        <IconButton label={zoomLabel} onClick={() => zoomPane(id)}>{maxed ? <Minimize2 size={14} /> : <Maximize2 size={14} />}</IconButton>
        <details className="anchored-menu pane-menu"><summary aria-label="Pane options" title="Pane options"><Ellipsis size={16} /></summary>
          <div className="inline-menu">
            {variants.map(([value, label]) => <Button key={value} onClick={event => menuClick(event, () => attempt(modeFor(id, value)))}>{label}</Button>)}
            <Button disabled={atLimit} title={disabledLabel} onClick={event => menuClick(event, () => split(id, 'left'))}>{msg('左に分割')}</Button>
            <Button disabled={atLimit} title={disabledLabel} onClick={event => menuClick(event, () => split(id, 'top'))}>{msg('上に分割')}</Button>
            {markdown && <>
              <Button disabled={atLimit} onClick={event => menuClick(event, () => pinSplit('right', 'preview'))}>{msg('右にプレビュー')}</Button>
              <Button disabled={atLimit} onClick={event => menuClick(event, () => pinSplit('bottom', 'preview'))}>{msg('下にプレビュー')}</Button>
              <Button onClick={event => menuClick(event, () => attempt(exportFiles([path!], null, true)))}>{msg('Markdownを別名で書き出す')}</Button>
              <Button onClick={event => menuClick(event, () => attempt(api.request('copy', { text: useApp.getState().documents[path!]?.content ?? '' })))}>{msg('Markdownをコピー')}</Button>
              {(mode === 'source' || mode === 'rich') && <Button onClick={event => menuClick(event, () =>
                window.dispatchEvent(new CustomEvent(selectionEvent, { detail: id })))}>{msg('選択範囲をMarkdownコピー')}</Button>}
            </>}
            {path && !markdown && <Button onClick={event => menuClick(event, () => attempt(exportCopy(path)))}>Export Copy</Button>}
            {path && mode && ['json', 'yaml', 'csv'].includes(fileType(path)) && <Button disabled={atLimit}
              onClick={event => menuClick(event, () => pinSplit('right', mode === 'source' ? 'structure' : 'source'))}>{msg('ソースと構造を並べる')}</Button>}
            {path && <Button onClick={event => menuClick(event, () => attempt(api.request('showFile', { path })))}>{msg('Finderで表示')}</Button>}
            <Button onClick={event => menuClick(event, () => movePaneToTab(id))}>{msg('新規タブへ移動')}</Button>
            <Button onClick={event => menuClick(event, () => attempt(moveWindow(id, null, true)))}>{msg('新規ウィンドウへ移動')}</Button>
            <Button onClick={event => menuClick(event, () => attempt(terminal('selected')))}>{msg('選択中の場所でターミナル')}</Button>
            {content.kind === 'terminal' && <Button onClick={event => menuClick(event, () => attempt(endPane(id)))}>{msg('ターミナルを終了')}</Button>}
          </div>
        </details>
        <IconButton label="Close Pane" onClick={() => attempt(endPane(id))}><X size={15} /></IconButton>
      </div>
    </header>
    <div className="pane-body"><Suspense fallback={<div className="loading">Loading…</div>}>{body}</Suspense></div>
  </section>
}
type Handle = { branch: string; horizontal: boolean; ratio: number; rect: Rect; parent: Rect }
const gap = 5
function layoutRects(node: Layout, rect: Rect, branch: string, panes: Map<string, Rect>, handles: Handle[]) {
  if (node.type === 'pane') { panes.set(node.paneId, rect); return }
  const horizontal = node.direction === 'horizontal'
  const length = horizontal ? 'width' : 'height'
  const offset = horizontal ? 'left' : 'top'
  const dividerSize = Math.min(gap, rect[length])
  const available = rect[length] - dividerSize
  const first = available * node.ratio
  handles.push({ branch, horizontal, ratio: node.ratio, parent: rect,
    rect: { ...rect, [offset]: rect[offset] + first, [length]: dividerSize } })
  layoutRects(node.first, { ...rect, [length]: first }, branch + '0', panes, handles)
  layoutRects(node.second, { ...rect, [offset]: rect[offset] + first + dividerSize, [length]: available - first }, branch + '1', panes, handles)
}
function SplitHandle({ handle: { branch, horizontal, ratio, rect, parent } }: { handle: Handle }) {
  const change = (event: PointerEvent<HTMLDivElement>) => {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return
    const origin = event.currentTarget.parentElement!.getBoundingClientRect()
    const length = horizontal ? parent.width : parent.height
    if (length <= gap) return
    const offset = horizontal ? event.clientX - origin.left - parent.left : event.clientY - origin.top - parent.top
    divider(branch, (offset - gap / 2) / (length - gap))
  }
  return <div className="split-handle" style={rect} role="separator" aria-label={horizontal ? 'Pane width' : 'Pane height'} aria-orientation={horizontal ? 'vertical' : 'horizontal'}
      aria-valuenow={Math.round(ratio * 100)} tabIndex={0} onPointerDown={event => event.currentTarget.setPointerCapture(event.pointerId)} onPointerMove={change}
      onKeyDown={event => {
        const delta = event.key === (horizontal ? 'ArrowRight' : 'ArrowDown') ? 0.04 : event.key === (horizontal ? 'ArrowLeft' : 'ArrowUp') ? -0.04 : 0
        if (delta) { event.preventDefault(); divider(branch, ratio + delta) }
      }} />
}
export function WorkspacePanes({ dark }: { dark: boolean }) {
  const data = useApp(state => state.model!)
  const tab = activeTab(data.workspace)
  const host = useRef<HTMLElement>(null)
  const drag = useRef<PaneDrag | null>(null)
  const [size, setSize] = useState({ width: 0, height: 0 })
  useLayoutEffect(() => {
    const main = host.current!
    const measure = () => setSize({ width: main.clientWidth, height: main.clientHeight })
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(main)
    return () => observer.disconnect()
  }, [])
  const full = { left: 0, top: 0, ...size }
  const panes = new Map<string, Rect>()
  const handles: Handle[] = []
  layoutRects(tab.layout, full, '', panes, handles)
  return <main ref={host} className="workspace-panes" data-pane-count={tab.panes.length} aria-label="Workspace panes">
    {/* Keep pane DOM in creation order so moving a split preserves live editors and PTYs. */}
    {tab.panes.map(pane => <PanePanel key={pane.id} tab={tab} pane={pane} settings={data.settings} dark={dark} drag={drag}
      rect={tab.maximized === pane.id ? full : panes.get(pane.id)!} hidden={!!tab.maximized && tab.maximized !== pane.id} />)}
    {!tab.maximized && handles.map(handle => <SplitHandle key={tab.id + ':' + handle.branch} handle={handle} />)}
  </main>
}
