import { registerEditorFocus } from './editor-focus'
import { useEffect, useRef } from 'react'
import { Compartment, EditorState, type Extension, Prec, Transaction } from '@codemirror/state'
import { bracketMatching, defaultHighlightStyle, foldGutter, foldKeymap, HighlightStyle, indentOnInput, indentUnit, syntaxHighlighting } from '@codemirror/language'
import { tags } from '@lezer/highlight'
import { closeBrackets, closeBracketsKeymap } from '@codemirror/autocomplete'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { EditorView, Decoration, ViewPlugin, drawSelection, highlightActiveLine, lineNumbers, keymap, placeholder, rectangularSelection } from '@codemirror/view'
import { highlightSelectionMatches, openSearchPanel, searchKeymap } from '@codemirror/search'
import { json, jsonParseLinter } from '@codemirror/lang-json'
import { linter, lintGutter } from '@codemirror/lint'
import { markdown, markdownLanguage } from '@codemirror/lang-markdown'
import { yaml } from '@codemirror/lang-yaml'
import { languages } from '@codemirror/language-data'
import { fileType, type DocumentState, type Pane, type Settings } from '../shared/model'
import { api } from './api'
import { msg, attempt, edit, model, toast, useApp, view } from './store'
import { findEvent, mermaidInsertEvent, selectionEvent, trackScroll } from './scroll'
import { clipboardPrefix, makePassage, markdownNoteLink, passageCopyEvent, pastePassage } from '../shared/note-links'
import { copyPassage } from './passage-links'
import { applySourceChanges, normalized } from './source-text'
import { mermaidInsertion } from '../shared/markdown'

const guides = ViewPlugin.fromClass(class {
  decorations
  constructor(public editor: EditorView) { this.decorations = this.read() }
  update() { this.decorations = this.read() }
  read() {
    const marks = []
    const width = this.editor.state.tabSize
    for (const { from, to } of this.editor.visibleRanges) {
      let at = this.editor.state.doc.lineAt(from).from
      while (at <= to) {
        const line = this.editor.state.doc.lineAt(at)
        const indent = line.text.match(/^[\t ]*/)?.[0] ?? ''
        for (let index = 0, column = 0; index < indent.length; index++) {
          if (column % width === 0) marks.push(Decoration.mark({ class: 'cm-indent-guide' }).range(line.from + index, line.from + index + 1))
          column += indent[index] === '\t' ? width - column % width : 1
        }
        at = line.to + 1
      }
    }
    return Decoration.set(marks, true)
  }
}, { decorations: plugin => plugin.decorations })
const colors = HighlightStyle.define([
  { tag: [tags.heading, tags.keyword, tags.modifier], color: 'var(--accent)', fontWeight: '600' },
  { tag: [tags.link, tags.url, tags.propertyName], color: 'var(--accent)' },
  { tag: [tags.string, tags.inserted], color: 'var(--success)' },
  { tag: [tags.number, tags.bool, tags.atom], color: 'var(--warning)' },
  { tag: tags.comment, color: 'var(--muted)', fontStyle: 'italic' },
  { tag: tags.strong, fontWeight: '700' }, { tag: tags.emphasis, fontStyle: 'italic' },
])
function features(settings: Settings, path: string): Extension {
  const type = fileType(path)
  const language = type === 'markdown' ? markdown({ base: markdownLanguage, codeLanguages: languages })
    : type === 'json' ? [json(), linter(jsonParseLinter()), lintGutter()] : type === 'yaml' ? yaml() : []
  return [
    language, settings.lineNumbers ? lineNumbers() : [], settings.autoIndent ? indentOnInput() : [],
    EditorState.tabSize.of(settings.tabSize), indentUnit.of(' '.repeat(settings.tabSize)),
    settings.wrap ? EditorView.lineWrapping : [], guides,
  ]
}
export function SourceEditor({ pane, document, settings, group, visible = true }: {
  pane: Pane; document: DocumentState; settings: Settings; group: string | null; visible?: boolean;
}) {
  const host = useRef<HTMLDivElement>(null)
  const editor = useRef<EditorView | null>(null)
  const config = useRef(new Compartment())
  const latest = useRef({ pane, document, settings, group, visible })
  latest.current = { pane, document, settings, group, visible }
  const value = useRef(document.content)
  const revision = useRef(document.revision)
  const lastSent = useRef(document.content)
  const applying = useRef(false)
  const find = useApp(state => state.find)
  const path = document.path
  const paneId = pane.id
  useEffect(() => {
    const { pane, document, settings, group } = latest.current
    value.current = document.content
    revision.current = document.revision
    lastSent.current = document.content
    const notify = () => {
      if (value.current !== lastSent.current) {
        lastSent.current = value.current
        edit(path, value.current, revision.current)
      }
    }
    const source = normalized(document.content)
    const initial = { anchor: Math.min(pane.view.anchor ?? 0, source.length), head: Math.min(pane.view.head ?? pane.view.anchor ?? 0, source.length) }
    let composition: ReturnType<typeof setTimeout> | undefined
    const instance = new EditorView({ parent: host.current!, state: EditorState.create({
      doc: source, selection: initial, extensions: [
        config.current.of(features(settings, path)), syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
        syntaxHighlighting(colors), history(), closeBrackets(), bracketMatching(), foldGutter(), drawSelection(),
        highlightActiveLine(), highlightSelectionMatches(), rectangularSelection(), placeholder('Start typing…'),
        Prec.high(keymap.of([...closeBracketsKeymap, ...defaultKeymap, ...historyKeymap, ...searchKeymap, ...foldKeymap, indentWithTab])),
        EditorView.contentAttributes.of({ 'aria-label': 'Source editor', spellcheck: 'false' }),
        EditorView.domEventHandlers({
          compositionend: () => { composition = setTimeout(notify, 0) },
          paste(event, instance) {
            const text = event.clipboardData?.getData('text/plain')
            if (!text?.startsWith(clipboardPrefix) || fileType(path) !== 'markdown' || instance.composing) return false
            const href = pastePassage(text, model().root, path)
            const { from, to } = instance.state.selection.main
            const label = instance.state.sliceDoc(from, to)
            if (!href) toast(msg('メモリンクの形式を確認してください'))
            else if (!label.trim() || label.includes('\n')) toast(msg('リンクを付けたい文を同じ行内で選択してください'))
            else {
              const insert = markdownNoteLink(label, href)
              instance.dispatch({ changes: { from, to, insert }, selection: { anchor: from + insert.length },
                scrollIntoView: true, userEvent: 'input.paste' })
            }
            return true
          },
        }),
        EditorView.updateListener.of(update => {
          if (update.docChanged && !applying.current) {
            value.current = applySourceChanges(value.current, update.changes)
            if (!update.view.composing) notify()
          }
          if (latest.current.visible && !applying.current && (update.selectionSet || update.docChanged)) {
            const { head, anchor } = update.state.selection.main
            view(paneId, { head, anchor })
          }
        }),
      ],
    }) })
    editor.current = instance
    const unregisterFocus = registerEditorFocus(instance.contentDOM, () => {
      const { doc, selection } = instance.state
      return () => {
        if (instance.state.doc === doc && !instance.state.selection.eq(selection)) instance.dispatch({ selection })
        instance.focus()
      }
    })
    const detach = trackScroll(instance.scrollDOM, paneId, group, pane.view.scroll ?? 0)
    const handleCommand = (event: Event) => {
      if (!latest.current.visible || (event as CustomEvent<string>).detail !== paneId) return
      if (event.type === passageCopyEvent) {
        const { from, to } = instance.state.selection.main
        const before = instance.state.sliceDoc(0, from)
        copyPassage(path, makePassage(instance.state.sliceDoc(from, to), before))
        return
      }
      if (event.type === findEvent) { openSearchPanel(instance); return }
      if (event.type === mermaidInsertEvent) {
        if (instance.composing || fileType(path) !== 'markdown') return
        const { at, insert, anchor } = mermaidInsertion(instance.state.doc.toString(), instance.state.selection.main.to)
        instance.dispatch({ changes: { from: at, insert }, selection: { anchor }, scrollIntoView: true, userEvent: 'input' })
        instance.focus()
        return
      }
      const { from, to } = instance.state.selection.main
      const selected = from === to ? value.current : value.current.slice(
        applySourceChanges(value.current, instance.state.changes({ from, to: value.current.replace(/\r\n/g, '\n').length })).length,
        applySourceChanges(value.current, instance.state.changes({ from: to, to: instance.state.doc.length })).length)
      attempt(api.request('copy', { text: selected }))
    }
    window.addEventListener(passageCopyEvent, handleCommand)
    window.addEventListener(selectionEvent, handleCommand)
    window.addEventListener(findEvent, handleCommand)
    window.addEventListener(mermaidInsertEvent, handleCommand)
    return () => {
      unregisterFocus(); clearTimeout(composition); detach()
      window.removeEventListener(selectionEvent, handleCommand); window.removeEventListener(findEvent, handleCommand)
      window.removeEventListener(passageCopyEvent, handleCommand)
      window.removeEventListener(mermaidInsertEvent, handleCommand)
      instance.destroy(); editor.current = null
    }
  }, [path, paneId])
  useEffect(() => {
    const instance = editor.current
    if (!visible || !instance) return
    instance.requestMeasure()
    if (instance.dom.closest('[data-active-pane="true"]') && !instance.dom.ownerDocument.querySelector('dialog[open]')) instance.focus()
  }, [path, paneId, visible])
  useEffect(() => {
    editor.current?.dispatch({ effects: config.current.reconfigure(features(settings, path)) })
  }, [settings, path])
  useEffect(() => {
    const instance = editor.current
    if (!instance || instance.composing) return
    revision.current = document.revision
    if (document.content === value.current) return
    const next = normalized(document.content)
    const previous = instance.state.doc.toString()
    value.current = document.content
    lastSent.current = document.content
    if (previous === next) return
    let start = 0, left = previous.length, right = next.length
    while (start < left && start < right && previous[start] === next[start]) start++
    while (left > start && right > start && previous[left - 1] === next[right - 1]) { left--; right-- }
    applying.current = true
    try { instance.dispatch({ changes: { from: start, to: left, insert: next.slice(start, right) }, annotations: Transaction.addToHistory.of(false) }) }
    finally { applying.current = false }
  }, [document.content, document.revision])
  useEffect(() => {
    const instance = editor.current
    if (!visible || !instance || find?.pane !== paneId || !find.line) return
    const line = instance.state.doc.line(Math.min(find.line, instance.state.doc.lines))
    instance.dispatch({ selection: { anchor: line.from, head: line.to }, scrollIntoView: true })
    instance.focus()
  }, [find, paneId, visible])
  const font = settings.editorFont.replace(/[";\\]/g, '')
  return <div className="source-host" ref={host} style={{ fontFamily: '"' + font + '", var(--mono)', fontSize: settings.editorSize, lineHeight: settings.lineHeight }} />
}
