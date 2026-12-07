import { registerEditorFocus } from './editor-focus'
import { useEffect, useRef, useState } from 'react'
import { Extension, Node, type Editor } from '@tiptap/core'
import { EditorContent, NodeViewWrapper, ReactNodeViewRenderer, useEditor, useEditorState, type NodeViewProps } from '@tiptap/react'
import { TextSelection } from '@tiptap/pm/state'
import StarterKit from '@tiptap/starter-kit'
import Link from '@tiptap/extension-link'
import Image from '@tiptap/extension-image'
import { TableKit } from '@tiptap/extension-table'
import TaskList from '@tiptap/extension-task-list'
import TaskItem from '@tiptap/extension-task-item'
import { BackgroundColor, Color, TextStyle } from '@tiptap/extension-text-style'
import { Bold, Code2, CodeXml, Highlighter, ImagePlus, Italic, Link2, List, ListChecks, ListOrdered, Minus, Paintbrush,
  Quote, Redo2, Strikethrough, Table2, Undo2 } from 'lucide-react'
import { type DocumentState, type Pane, type Settings } from '../shared/model'
import { clipboardPrefix, passageCopyEvent, pastePassage } from '../shared/note-links'
import { mermaidFence } from '../shared/markdown'
import { api } from './api'
import { msg, attempt, edit, failure, model, save, toast, view } from './store'
import { copyPassage, selectedPassage } from './passage-links'
import { follow, LocalImage } from './markdown-view'
import { findEvent, mermaidInsertEvent, selectionEvent, useScroll } from './scroll'
import { RichMarkdown, safeHref, serializeBlock } from './rich-markdown'
import { IconButton, Prompt, usePopoverDismissal } from './ui'

const origin = Extension.create({
  name: 'sourcePosition',
  addGlobalAttributes: () => [{ types: ['paragraph', 'heading', 'blockquote', 'bulletList', 'orderedList', 'taskList',
    'table', 'codeBlock', 'horizontalRule', 'rawBlock'],
  attributes: { origin: { default: null, rendered: false } } }],
})
const rawBlock = Node.create({
  name: 'rawBlock', group: 'block', atom: true, selectable: true,
  addAttributes: () => ({ source: { default: '', rendered: false } }),
  renderHTML: () => ['div', { 'data-raw-block': '' }],
  addNodeView: () => ReactNodeViewRenderer(({ node }: NodeViewProps) =>
    <NodeViewWrapper className="raw-block" contentEditable={false}>
      <span>{msg('Markdown 原文')}</span><pre>{node.attrs.source}</pre>
    </NodeViewWrapper>),
})
function imageFor(path: string) {
  return Image.extend({
    addNodeView: () => ReactNodeViewRenderer(({ node }: NodeViewProps) =>
      <NodeViewWrapper as="span" className="rich-image" contentEditable={false}><LocalImage
        path={path} href={String(node.attrs.src ?? '')} alt={String(node.attrs.alt ?? '')} title={node.attrs.title} />
      </NodeViewWrapper>),
  }).configure({ inline: true, allowBase64: false })
}
const colors = ['#D4D8E0', '#E06C75', '#E5C07B', '#A3BE8C', '#82AAFF', '#C5A7E8', '#3D4555']
function Palette({ editor, background, label }: { editor: Editor; background: boolean; label: string }) {
  const [open, set] = useState(false)
  const menu = useRef<HTMLDivElement>(null)
  usePopoverDismissal(menu, open, () => set(false))
  const [hex, setHex] = useState(background ? '#3D4555' : '#E06C75')
  const apply = (value: string) => {
    if (!/^#[0-9a-f]{6}$/i.test(value)) { toast(msg('カラーコードを #RRGGBB 形式で入力してください')); return }
    const next = editor.chain().focus()
    if (background) next.setBackgroundColor(value).run()
    else next.setColor(value).run()
    set(false)
  }
  return <div className="color-menu" ref={menu}>
    <IconButton label={label} aria-expanded={open} onMouseDown={event => event.preventDefault()}
      onClick={() => set(value => !value)}>{background ? <Highlighter size={15} /> : <Paintbrush size={15} />}</IconButton>
    {open && <div className="color-options" aria-label={label}>
      <div className="color-swatches">{colors.map(value => <button type="button" key={value}
        className="swatch" aria-label={label + ' ' + value} title={value} style={{ background: value }}
        onMouseDown={event => event.preventDefault()} onClick={() => apply(value)} />)}</div>
      <form onSubmit={event => { event.preventDefault(); apply(hex) }}>
        <input aria-label={label + ' HEX'} maxLength={7} value={hex} onChange={event => setHex(event.target.value)} />
        <button type="submit" className="button">{msg('適用')}</button>
      </form>
      <button type="button" className="button" onClick={() => {
        const next = editor.chain().focus()
        if (background) next.unsetBackgroundColor().removeEmptyTextStyle().run()
        else next.unsetColor().removeEmptyTextStyle().run()
        set(false)
      }}>{msg('色をリセット')}</button>
    </div>}
  </div>
}
export function RichEditor({ pane, document, settings, group, visible }: {
  pane: Pane; document: DocumentState; settings: Settings; group: string | null; visible: boolean;
}) {
  const snapshot = useRef<RichMarkdown | null>(null)
  if (!snapshot.current) snapshot.current = new RichMarkdown(document.content)
  const value = useRef(document.content)
  const revision = useRef(document.revision)
  const scroller = useRef<HTMLDivElement>(null)
  const [prompt, setPrompt] = useState<'link' | 'find' | null>(null)
  const id = pane.id
  const path = document.path
  const commit = ({ editor }: { editor: Editor }) => {
    if (editor.view.composing) return
    const next = snapshot.current!.serialize(editor.getJSON())
    if (next !== value.current) { value.current = next; edit(path, next, revision.current) }
  }
  const instance = useRef<Editor | null>(null)
  const editor = useEditor({
    immediatelyRender: false,
    extensions: [StarterKit.configure({ link: false, underline: false }), origin, rawBlock,
      Link.configure({ openOnClick: false, linkOnPaste: false, autolink: false, isAllowedUri: safeHref }),
      TextStyle, Color, BackgroundColor, TaskList, TaskItem.configure({ nested: true }), TableKit, imageFor(path)],
    content: snapshot.current.doc,
    editorProps: {
      attributes: { 'aria-label': msg('リッチテキストエディタ'), role: 'textbox', 'aria-multiline': 'true', spellcheck: 'false' },
      handlePaste(view, event) {
        const source = event.clipboardData?.getData('text/plain')
        if (source?.startsWith(clipboardPrefix)) {
          const href = pastePassage(source, model().root, path)
          const { from, to, empty } = view.state.selection
          const link = view.state.schema.marks.link
          if (!href) toast(msg('メモリンクの形式を確認してください'))
          else if (empty) toast(msg('リンクを付けたい文を選択してください'))
          else {
            // AllSelection uses document boundaries, not paragraph positions.
            // ProseMirror applies marks only to the selected linkable inline text.
            const transaction = view.state.tr.addMark(from, to, link.create({ href }))
            if (transaction.docChanged) view.dispatch(transaction.removeStoredMark(link).scrollIntoView())
            else if (!view.state.doc.rangeHasMark(from, to, link)) toast(msg('リンクを付けられる文を選択してください'))
          }
          return true
        }
        if (!source || view.state.selection.$from.parent.type.spec.code || !mermaidFence(source)) return false
        // Preserve the fence as a Markdown block, including syntax the rich editor would escape.
        const block = view.state.schema.nodes.rawBlock.create({ source })
        view.dispatch(view.state.tr.replaceSelectionWith(block).scrollIntoView())
        return true
      },
      handleClick: (_view, _pos, event) => {
        const anchor = (event.target as HTMLElement).closest<HTMLAnchorElement>('a[href]')
        if (!anchor || !event.metaKey || !event.isTrusted) return false
        event.preventDefault()
        attempt(follow(path, anchor.getAttribute('href')!))
        return true
      },
      handleDOMEvents: { compositionend: () => {
        setTimeout(() => { if (instance.current && !instance.current.isDestroyed) commit({ editor: instance.current }) }, 0)
        return false
      } },
    },
    onCreate({ editor }) {
      snapshot.current!.bind(editor.getJSON())
      if (pane.view.anchor !== undefined) editor.commands.setTextSelection({
        from: Math.max(1, Math.min(pane.view.anchor, editor.state.doc.content.size)),
        to: Math.max(1, Math.min(pane.view.head ?? pane.view.anchor, editor.state.doc.content.size)),
      })
    },
    onUpdate: commit,
    onSelectionUpdate({ editor }) {
      if (visible) view(id, { anchor: editor.state.selection.anchor, head: editor.state.selection.head })
    },
  }, [path, id])
  instance.current = editor
  const editorLabel = msg('リッチテキストエディタ')
  useEffect(() => {
    if (editor && !editor.isDestroyed) editor.view.dom.setAttribute('aria-label', editorLabel)
  }, [editor, editorLabel])
  const active = useEditorState({ editor, selector: ({ editor }) => ({
    bold: !!editor?.isActive('bold'), italic: !!editor?.isActive('italic'), strike: !!editor?.isActive('strike'),
    code: !!editor?.isActive('code'), heading: editor?.getAttributes('heading').level as 1 | 2 | 3 | 4 | 5 | 6 | undefined,
  }) })
  useScroll(scroller, id, group, pane.view.scroll ?? 0)
  useEffect(() => {
    if (!visible || !editor || editor.isDestroyed) return
    const dom = editor.view.dom
    const unregisterFocus = registerEditorFocus(dom, () => {
      const { doc, selection } = editor.state
      return () => {
        if (editor.isDestroyed) return
        if (editor.state.doc === doc && !editor.state.selection.eq(selection)) {
          editor.view.dispatch(editor.state.tr.setSelection(selection))
        }
        editor.view.focus()
      }
    })
    if (dom.closest('[data-active-pane="true"]') && !dom.ownerDocument.querySelector('dialog[open]')) editor.view.focus()
    return unregisterFocus
  }, [editor, visible])
  useEffect(() => {
    if (!editor || editor.isDestroyed || editor.view.composing) return
    revision.current = document.revision
    if (document.content === value.current) return
    value.current = document.content
    snapshot.current = new RichMarkdown(document.content)
    const position = editor.state.selection
    editor.chain().setMeta('addToHistory', false).setContent(snapshot.current.doc, { emitUpdate: false }).run()
    snapshot.current.bind(editor.getJSON())
    const size = editor.state.doc.content.size
    editor.commands.setTextSelection({ from: Math.min(position.from, size), to: Math.min(position.to, size) })
  }, [editor, document.content, document.revision])
  useEffect(() => {
    if (!editor) return
    const handler = (event: Event) => {
      if (!visible || (event as CustomEvent<string>).detail !== id) return
      if (event.type === passageCopyEvent) { copyPassage(path, selectedPassage(editor.view.dom)); return }
      if (event.type === findEvent) { setPrompt('find'); return }
      if (event.type === mermaidInsertEvent) {
        if (editor.isDestroyed || editor.view.composing) return
        const { state } = editor
        const { $to, empty } = state.selection
        const block = $to.depth ? $to.node(1) : null
        const replace = empty && block?.type.name === 'paragraph' && block.content.size === 0
        const after = $to.depth ? $to.after(1) : $to.pos
        const at = replace ? $to.before(1) : after
        const tr = state.tr.replaceWith(at, after, state.schema.nodes.codeBlock.create({ language: 'mermaid' }))
        editor.view.dispatch(tr.setSelection(TextSelection.create(tr.doc, at + 1)).scrollIntoView())
        editor.view.focus()
        return
      }
      const selected = editor.state.selection
      const blocks = selected.content().content.toJSON()
      const text = selected.empty ? value.current : Array.isArray(blocks) ? blocks.map(serializeBlock).join('\n\n') : ''
      attempt(api.request('copy', { text }))
    }
    const off = api.on('images', data => {
      if (data.path === path && editor.isFocused) for (const src of data.hrefs) editor.chain().focus().setImage({ src }).run()
    })
    window.addEventListener(passageCopyEvent, handler)
    window.addEventListener(selectionEvent, handler)
    window.addEventListener(findEvent, handler)
    window.addEventListener(mermaidInsertEvent, handler)
    return () => { off(); window.removeEventListener(passageCopyEvent, handler); window.removeEventListener(selectionEvent, handler); window.removeEventListener(findEvent, handler); window.removeEventListener(mermaidInsertEvent, handler) }
  }, [editor, id, path, visible])
  async function attach() {
    const href = await api.request('addImage', { path })
    if (href) editor?.chain().focus().setImage({ src: href }).run()
  }
  function findText(text: string) {
    if (!editor) return
    let match: { from: number; to: number } | null = null
    editor.state.doc.descendants((node, position) => {
      if (match || !node.isText) return !match
      const index = node.text?.indexOf(text) ?? -1
      if (index >= 0) match = { from: position + index, to: position + index + text.length }
      return !match
    })
    if (match) editor.chain().focus().setTextSelection(match).scrollIntoView().run()
    else toast(msg('ペイン内に一致する文字がありません'))
  }
  const font = settings.editorFont.replace(/[";\\]/g, '')
  return <div className="rich-sheet" data-attachment-for={path}>
    {editor && <div className="rich-toolbar" aria-label={msg('リッチテキストの書式')}>
      <select aria-label={msg('見出しレベル')} value={active?.heading ?? 0} onChange={event => {
        const level = Number(event.target.value) as 0 | 1 | 2 | 3 | 4 | 5 | 6
        if (level) editor.chain().focus().setHeading({ level }).run()
        else editor.chain().focus().setParagraph().run()
      }}><option value={0}>{msg('段落')}</option>{[1, 2, 3, 4, 5, 6].map(level => <option key={level} value={level}>{msg('見出し {0}', level)}</option>)}</select>
      <IconButton label={msg('太字')} aria-pressed={active?.bold} onClick={() => editor.chain().focus().toggleBold().run()}><Bold size={15} /></IconButton>
      <IconButton label={msg('斜体')} aria-pressed={active?.italic} onClick={() => editor.chain().focus().toggleItalic().run()}><Italic size={15} /></IconButton>
      <IconButton label={msg('打ち消し線')} aria-pressed={active?.strike} onClick={() => editor.chain().focus().toggleStrike().run()}><Strikethrough size={15} /></IconButton>
      <IconButton label={msg('インラインコード')} aria-pressed={active?.code} onClick={() => editor.chain().focus().toggleCode().run()}><Code2 size={15} /></IconButton>
      <Palette editor={editor} background={false} label={msg('文字色')} /><Palette editor={editor} background label={msg('背景色')} />
      <span className="tool-divider" />
      <IconButton label={msg('箇条書き')} onClick={() => editor.chain().focus().toggleBulletList().run()}><List size={15} /></IconButton>
      <IconButton label={msg('番号付きリスト')} onClick={() => editor.chain().focus().toggleOrderedList().run()}><ListOrdered size={15} /></IconButton>
      <IconButton label={msg('チェックリスト')} onClick={() => editor.chain().focus().toggleTaskList().run()}><ListChecks size={15} /></IconButton>
      <IconButton label={msg('引用')} onClick={() => editor.chain().focus().toggleBlockquote().run()}><Quote size={15} /></IconButton>
      <IconButton label={msg('リンク')} onClick={() => setPrompt('link')}><Link2 size={15} /></IconButton>
      <IconButton label={msg('画像を添付')} onClick={() => attempt(attach())}><ImagePlus size={15} /></IconButton>
      <IconButton label={msg('表を挿入')} onClick={() => editor.chain().focus().insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run()}><Table2 size={15} /></IconButton>
      <IconButton label={msg('コードブロック')} onClick={() => editor.chain().focus().toggleCodeBlock().run()}><CodeXml size={15} /></IconButton>
      <IconButton label={msg('水平線')} onClick={() => editor.chain().focus().setHorizontalRule().run()}><Minus size={15} /></IconButton>
      <span className="tool-divider" />
      <IconButton label={msg('取り消す')} onClick={() => editor.chain().focus().undo().run()}><Undo2 size={15} /></IconButton>
      <IconButton label={msg('やり直す')} onClick={() => editor.chain().focus().redo().run()}><Redo2 size={15} /></IconButton>
    </div>}
    <div className="rich-scroll" ref={scroller}>
      <EditorContent className="prose" editor={editor} style={{ fontFamily: '"' + font + '", var(--ui)', fontSize: settings.editorSize, lineHeight: settings.lineHeight }} />
    </div>
    {prompt === 'link' && <Prompt label={msg('リンク先')} value={editor?.getAttributes('link').href} close={() => setPrompt(null)} submit={href => {
      if (!safeHref(href)) { failure(new Error(msg('このリンク形式は利用できません'))); return }
      editor?.chain().focus().extendMarkRange('link').setLink({ href }).run()
      attempt(save([path]))
    }} />}
    {prompt === 'find' && <Prompt label={msg('ペイン内検索')} close={() => setPrompt(null)} submit={findText} />}
  </div>
}
