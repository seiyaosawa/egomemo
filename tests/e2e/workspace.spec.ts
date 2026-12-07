import { test as base, expect, _electron as electron, type ElectronApplication, type Page } from '@playwright/test'
import { mkdtemp, mkdir, readFile, realpath, rename, rm, symlink, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { makeWorkspace, splitPane } from '../../src/shared/layout'
import { welcomeFile, welcomeNote } from '../../src/shared/welcome'
import { defaultSettings } from '../../src/shared/model'

type Workspace = {
  app: ElectronApplication; page: Page; root: string; output: string; temp: string; profile: string
  launch: () => Promise<{ app: ElectronApplication; page: Page }>
  chooseFile: (app: ElectronApplication, path: string) => Promise<void>
}
const test = base.extend<{ egomemo: Workspace; editorMode: 'source' | 'rich'; library: 'returning' | 'fresh' | 'existing' }>({
  editorMode: ['source', { option: true }],
  library: ['returning', { option: true }],
  egomemo: async ({ editorMode, library }, use) => {
    const temp = await realpath(await mkdtemp(join(tmpdir(), 'egomemo-e2e-')))
    const profile = join(temp, 'profile')
    const root = join(profile, 'notes')
    const output = join(temp, '書き出し')
    const apps = new Set<ElectronApplication>()
    await mkdir(output)
    await mkdir(profile)
    if (editorMode === 'source') {
      await writeFile(join(profile, 'settings.json'), JSON.stringify({ ...defaultSettings, mode: 'source' }))
    }
    if (library === 'returning') {
      await writeFile(join(profile, 'welcome-guide-seen.json'), 'true')
    } else if (library === 'existing') {
      await writeFile(join(profile, 'settings.json'), JSON.stringify({ ...defaultSettings, mode: editorMode, restoreSession: false }))
      await mkdir(root)
      await writeFile(join(root, 'My own note.md'), '# A personal note')
    }
    const chooseFile = async (app: ElectronApplication, file: string) => {
      await app.evaluate((_electron, path) => {
        (globalThis as typeof globalThis & { e2eFile?: string }).e2eFile = path
      }, file)
    }
    async function launch() {
      const executablePath = process.env.EGOMEMO_TEST_EXECUTABLE
      const app = await electron.launch({
        ...(executablePath ? { executablePath } : {}),
        args: [...(executablePath ? [] : ['.']), '--user-data-dir=' + profile],
        chromiumSandbox: process.platform === 'darwin', timeout: 20_000,
      })
      apps.add(app)
      app.on('close', () => apps.delete(app))
      // Playwright operates the real app and IPC. Only OS dialog selections
      // are supplied here using isolated fixture paths on this test process.
      await app.evaluate(({ dialog }, output) => {
        Object.defineProperty(dialog, 'showOpenDialog', { configurable: true, value: async (_window: unknown, options: Electron.OpenDialogOptions) => {
          const file = (globalThis as typeof globalThis & { e2eFile?: string }).e2eFile
          const path = options.title?.includes('書き出し') ? output : file
          return path ? { canceled: false, filePaths: [path] } : { canceled: true, filePaths: [] }
        } })
        Object.defineProperty(dialog, 'showSaveDialog', { configurable: true, value: async (_window: unknown, options: Electron.SaveDialogOptions) => {
          const name = options.defaultPath?.split('/').at(-1)
          return name ? { canceled: false, filePath: output + '/' + name } : { canceled: true }
        } })
        Object.defineProperty(dialog, 'showMessageBox', { configurable: true, value: async (_window: unknown, options: Electron.MessageBoxOptions) => {
          const state = globalThis as typeof globalThis & { e2eLastConfirmation?: string; e2eCancelConfirmation?: boolean }
          state.e2eLastConfirmation = options.message
          return { response: state.e2eCancelConfirmation ? 0 : 1, checkboxChecked: false }
        } })
      }, output)
      const page = await app.firstWindow()
      await expect(page.getByRole('tablist', { name: 'Workspace tabs' })).toBeVisible()
      return { app, page }
    }
    try {
      const current = await launch()
      await use({ ...current, temp, profile, root, output, launch, chooseFile })
    } finally {
      await Promise.allSettled([...apps].map(app => app.close()))
      await rm(temp, { recursive: true, force: true })
    }
  },
})
const active = (page: Page) => page.locator('[data-active-pane="true"]')
const shell = (page: Page) => page.locator('.xterm-helper-textarea')
const tree = (page: Page) => page.getByRole('tree', { name: 'Notes and files' })
const source = (page: Page) => active(page).getByLabel('Source editor', { exact: true })
const mode = (page: Page, name: string) => active(page).getByRole('button', { name, exact: true })
const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const tabCount = (page: Page, count: number) => expect(page.getByTestId('pane-count')).toHaveText(count + '/5 panes')

async function importViaExplorer(page: Page, kind: 'Files' | 'Folder' = 'Files') {
  await page.getByRole('complementary', { name: 'Explorer' }).getByLabel('Import', { exact: true }).click()
  await page.getByRole('button', { name: 'Import ' + kind + '…', exact: true }).click()
}
async function addTab(page: Page, name: string) {
  await page.getByRole('button', { name: 'New Tab', exact: true }).click()
  await page.getByRole('tab', { selected: true }).dblclick()
  const dialog = page.getByRole('dialog', { name: 'タブ名' })
  await dialog.getByRole('textbox').fill(name)
  await dialog.getByRole('button', { name: '保存' }).click()
}
async function openFile(page: Page, name: string) {
  await tree(page).getByRole('button', { name, exact: true }).click()
  await expect(active(page)).toHaveAttribute('aria-label', name)
}
async function readyTerminal(app: ElectronApplication, page: Page) {
  await expect(page.getByLabel('Terminal pane', { exact: true })).toBeVisible()
  // xterm's IME textarea is deliberately zero-sized on some platforms.
  // Wait on the visible shell output and then focus the input element.
  await expect.poll(async () => {
    const problem = (await page.locator('.terminal-view .unavailable').allTextContents())[0]
    if (problem) throw new Error(problem)
    return (await page.locator('.xterm-rows').textContent())?.trim() ?? ''
  }).not.toBe('')
  await app.evaluate(({ app, BrowserWindow }) => {
    if (process.platform === 'darwin') app.focus({ steal: true })
    BrowserWindow.getAllWindows()[0]?.focus()
  })
  await shell(page).focus()
  await expect(shell(page)).toBeFocused()
}
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO8C6f8AAAAASUVORK5CYII=', 'base64')

function pdfFixture(pages = 1) {
  const stream = 'BT /F1 18 Tf 45 210 Td (Review PDF) Tj ET'
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R' + Array.from({ length: pages - 1 }, (_, i) => ' ' + (i + 6) + ' 0 R').join('') + '] /Count ' + pages + ' >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 260] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    '<< /Length ' + stream.length + ' >>\nstream\n' + stream + '\nendstream',
  ]
  objects.push(...Array.from({ length: pages - 1 }, () => objects[2]))
  let data = '%PDF-1.4\n'
  const offsets = [0]
  for (const [index, object] of objects.entries()) {
    offsets.push(data.length)
    data += (index + 1) + ' 0 obj\n' + object + '\nendobj\n'
  }
  const position = data.length
  data += 'xref\n0 ' + offsets.length + '\n0000000000 65535 f \n'
    + offsets.slice(1).map(value => String(value).padStart(10, '0') + ' 00000 n \n').join('')
    + 'trailer\n<< /Size ' + offsets.length + ' /Root 1 0 R >>\nstartxref\n' + position + '\n%%EOF\n'
  return data
}

test('A: starts with a focused note, autosaves Japanese text, changes text color, and exports exact Markdown', async ({ egomemo }, testInfo) => {
  const { app, page, root, output } = egomemo
  const preferences = await app.evaluate(({ BrowserWindow }) => {
    const contents = BrowserWindow.getAllWindows()[0].webContents as Electron.WebContents & {
      getLastWebPreferences(): Electron.WebPreferences
    }
    const preferences = contents.getLastWebPreferences()
    return { isolated: preferences.contextIsolation, sandbox: preferences.sandbox, node: preferences.nodeIntegration }
  })
  expect(preferences).toEqual({ isolated: true, sandbox: true, node: false })
  await expect(source(page)).toBeFocused()
  await expect(active(page)).toHaveAttribute('aria-label', 'Untitled.md')
  await page.screenshot({ path: testInfo.outputPath('source-mode.png'), animations: 'disabled' })
  const note = '# 議事録\n\nレビューの内容です。\n\n$$x^2 + y^2$$\n\n<custom-note>原文保持</custom-note>\n'
  const path = join(root, 'Untitled.md')
  await page.keyboard.insertText(note)
  await expect.poll(() => readFile(path, 'utf8')).toBe(note)
  await mode(page, 'Toggle Preview').click()
  await expect(active(page).getByRole('heading', { name: '議事録' })).toBeVisible()
  await expect(active(page).locator('.katex')).toBeVisible()
  await active(page).getByLabel('Pane options', { exact: true }).click()
  await mode(page, 'リッチテキスト').click()
  const editor = active(page).getByLabel('リッチテキストエディタ')
  const text = editor.getByText('レビューの内容です。')
  await text.click()
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowLeft' : 'Home')
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+Shift+ArrowRight' : 'Shift+End')
  await expect.poll(() => editor.evaluate(() => getSelection()?.toString())).toBe('レビューの内容です。')
  await mode(page, '文字色').click()
  await mode(page, '文字色 #E06C75').click()
  await page.keyboard.press(mod + '+s')
  await expect.poll(() => readFile(path, 'utf8')).toBe(note.replace('レビューの内容です。', '<span style="color: #E06C75;">レビューの内容です。</span>'))
  await mode(page, 'Export .md').click()
  await expect(page.getByText('Exported 1 note', { exact: true })).toBeVisible()
  expect(await readFile(join(output, 'Untitled.md'), 'utf8')).toBe(await readFile(path, 'utf8'))
})

test('B and C: keeps 5, 2 and 1 panes independent and preserves the hidden Explorer', async ({ egomemo }) => {
  const { page, root } = egomemo
  const items = { '設計.md': '# 設計', '設定.json': '{"日本語":true}', '検証.txt': '確認', '構造.yaml': '項目: 1', '集計.csv': '名前,件数\nメモ,3' }
  await Promise.all(Object.entries(items).map(([name, content]) => writeFile(join(root, name), content)))
  await mkdir(join(root, '資料'))
  await writeFile(join(root, '資料', '注記.txt'), 'サブフォルダ')
  await addTab(page, 'タブA')
  for (const [index, name] of Object.keys(items).entries()) {
    if (index) await mode(page, index % 2 ? 'Split Right' : 'Split Down').click()
    await openFile(page, name)
  }
  await tabCount(page, 5)
  await expect(mode(page, 'Split Right')).toBeDisabled()
  await expect(mode(page, 'Split Down')).toBeDisabled()
  await expect(page.locator('[data-pane-id]')).toHaveCount(5)
  await addTab(page, 'タブB')
  await mode(page, 'Split Right').click()
  await tabCount(page, 2)
  await addTab(page, 'タブC')
  await tabCount(page, 1)
  await tree(page).getByRole('button', { name: '資料', exact: true }).click()
  await expect(tree(page).getByRole('button', { name: '注記.txt', exact: true })).toBeVisible()
  const separator = page.getByRole('separator', { name: 'Explorer width' })
  const rect = (await separator.boundingBox())!
  await page.mouse.move(rect.x + 2, rect.y + 80)
  await page.mouse.down()
  await page.mouse.move(rect.x + 43, rect.y + 80, { steps: 5 })
  await page.mouse.up()
  const sidebar = page.getByRole('complementary', { name: 'Explorer' })
  await expect.poll(async () => (await sidebar.boundingBox())!.width).toBeGreaterThan(265)
  const width = (await sidebar.boundingBox())!.width
  const toggle = page.getByRole('button', { name: 'Toggle Explorer' })
  await toggle.click()
  await expect(sidebar).toHaveCount(0)
  expect((await page.getByRole('main').boundingBox())!.x).toBe(0)
  await page.getByRole('tab', { name: 'タブA', exact: true }).click()
  await tabCount(page, 5)
  await expect(page.locator('[data-pane-id]')).toHaveCount(5)
  await page.getByRole('tab', { name: 'タブB', exact: true }).click()
  await tabCount(page, 2)
  await toggle.click()
  expect((await sidebar.boundingBox())!.width).toBe(width)
  await expect(tree(page).getByRole('button', { name: '注記.txt', exact: true })).toBeVisible()
})

test('D: restores layout and Explorer and starts a fresh, real PTY after restart', async ({ egomemo }) => {
  const { app, page, root, launch } = egomemo
  await addTab(page, '作業')
  const explorer = page.getByRole('complementary', { name: 'Explorer' })
  await explorer.getByRole('button', { name: 'New Note' }).click()
  await expect(source(page)).toBeFocused()
  await explorer.getByRole('button', { name: 'Open Terminal' }).click()
  await tabCount(page, 2)
  await expect(page.getByLabel('Source editor')).toBeVisible()
  await readyTerminal(app, page)
  await page.keyboard.type("printf '%s%s\\n' 'EGOMEMO_' 'PTY'")
  await page.keyboard.press('Enter')
  await expect(page.locator('.xterm-rows')).toContainText('EGOMEMO_PTY')
  await expect(page.locator('.terminal-directory')).toHaveText(root)
  await addTab(page, '閲覧')
  await page.getByRole('tab', { name: '作業', exact: true }).click()
  await expect(page.locator('.xterm-rows')).toContainText('EGOMEMO_PTY')
  await page.getByRole('button', { name: 'Toggle Explorer' }).click()
  await app.close()
  const reopened = await launch()
  await expect(reopened.page.getByRole('tab', { name: '作業', selected: true })).toBeVisible()
  await expect(reopened.page.getByRole('tab', { name: '閲覧' })).toBeVisible()
  await tabCount(reopened.page, 2)
  await expect(reopened.page.getByRole('complementary')).toHaveCount(0)
  await readyTerminal(reopened.app, reopened.page)
  await expect(reopened.page.locator('.xterm-rows')).not.toContainText('EGOMEMO_PTY')
  await reopened.page.keyboard.type("printf '%s%s\\n' 'NEW_' 'SHELL'")
  await reopened.page.keyboard.press('Enter')
  await expect(reopened.page.locator('.xterm-rows')).toContainText('NEW_SHELL')
})

test('E: opens PDF, image, JSON, math, and Mermaid through the actual app', async ({ egomemo }, testInfo) => {
  const { page, root } = egomemo
  const note = [
    '# ワークスペース設計', '', 'Markdown・タブ・資料を、ひとつのローカルフォルダに。', '',
    '## 保存フロー', '', '- [x] 編集をリビジョンとして記録', '- [x] 外部の変更を確認', '- [ ] レビュー完了',
    '', String.fromCharCode(96).repeat(3) + 'mermaid', 'flowchart LR', '  A[編集] --> B{変更を確認}', '  B --> C[保存]', String.fromCharCode(96).repeat(3),
    '', '$$S = \\sum_{i=1}^{n} a_i$$', '',
  ].join('\n')
  await mkdir(join(root, '資料'))
  await Promise.all([
    writeFile(join(root, '設計.md'), note), writeFile(join(root, '参照.pdf'), pdfFixture()), writeFile(join(root, '図.png'), png),
    writeFile(join(root, '設定.json'), JSON.stringify({ workspace: { 保存: true, 最大ペイン数: 5, データ: 'ローカル' }, scope: ['notes', 'assets'] }, null, 2)),
    writeFile(join(root, '資料', '会議.txt'), '合成テキスト'),
  ])
  await openFile(page, '参照.pdf')
  await expect(active(page).getByLabel('PDF ページ 1')).toBeVisible()
  await expect(active(page).locator('.textLayer')).toContainText('Review PDF')
  await openFile(page, '図.png')
  await expect(active(page).getByRole('img', { name: '図.png' })).toBeVisible()
  await openFile(page, '設定.json')
  await expect(active(page).getByLabel('JSONツリー')).toContainText('最大ペイン数')
  await openFile(page, '設計.md')
  await mode(page, 'Toggle Preview').click()
  await expect(active(page).getByRole('img', { name: 'Mermaid の図' })).toBeVisible({ timeout: 15_000 })
  await active(page).getByLabel('Pane options', { exact: true }).click()
  await active(page).getByRole('button', { name: 'ソース', exact: true }).last().click()
  await expect(source(page)).toBeVisible()
  await active(page).getByLabel('Pane options', { exact: true }).click()
  await active(page).getByRole('button', { name: '右にプレビュー', exact: true }).click()
  await expect(active(page).getByRole('img', { name: 'Mermaid の図' })).toBeVisible()
  await mode(page, 'Split Down').click()
  await openFile(page, '設定.json')
  await expect(active(page).getByLabel('JSONツリー')).toBeVisible()
  await page.getByRole('tab', { selected: true }).dblclick()
  const rename = page.getByRole('dialog', { name: 'タブ名' })
  await rename.getByRole('textbox').fill('設計レビュー')
  await rename.getByRole('button', { name: '保存' }).click()
  const divider = page.getByRole('separator', { name: 'Pane height' })
  for (let i = 0; i < 5; i++) await divider.press('ArrowDown')
  await page.screenshot({ path: testInfo.outputPath('workspace.png'), animations: 'disabled' })
})

test('HTML: reads a 6 MB static news report and a quiz in an isolated narrow pane', async ({ egomemo }, testInfo) => {
  const { app, page, root, temp, chooseFile } = egomemo
  let requests = 0
  const server = createServer((_request, response) => { requests++; response.end('test') })
  try {
    await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve))
    const address = server.address()
    if (!address || typeof address === 'string') throw new Error('Test listener has no port')
    const external = 'http://127.0.0.1:' + address.port + '/egomemo-fixture'
    const article = (index: number) => '<details class="news"><summary>記事 ' + index
      + '</summary><p class="article-body">記事の本文 ' + index + ' ' + 'local preview. '.repeat(360) + '</p></details>'
    const articles = Array.from({ length: 1150 }, (_, index) => article(index + 1))
    const report = '<!doctype html><html lang="ja"><head><style>body{font-family:sans-serif;padding:12px;color:#132747}'
      + '.news{border:1px solid #bbb;margin:2px}.section{color:rgb(10, 45, 100)}'
      + '.article-body{overflow-wrap:anywhere} @import url("' + external + '");</style></head>'
      + '<body><h1>合成ニュース速報</h1><a href="#date-24">11月24日へ</a>'
      + '<a id="external" href="' + external + '" target="_blank">外部リソース</a>'
      + '<img src="' + external + '"><script>document.body.dataset.scriptRan="true"</script>'
      + '<h2 class="section" id="date-02">12月2日</h2>' + articles.slice(0, 1080).join('')
      + '<h2 class="section" id="date-24">11月24日</h2>' + articles.slice(1080).join('') + '</body></html>'
    expect(Buffer.byteLength(report)).toBeGreaterThan(6_000_000)
    const quiz = join(temp, 'クイズ.htm')
    await writeFile(join(root, 'ニュース.html'), report)
    await writeFile(quiz, '<!doctype html><h1>資料</h1><a href="#quiz">クイズへ</a><div style="height:650px"></div>'
      + '<h2 id="quiz">確認クイズ</h2><details><summary>正解を表示</summary><p>正解はローカル保存です。</p></details>')
      await mode(page, 'Split Right').click()
    await openFile(page, 'ニュース.html')
    const iframe = active(page).locator('iframe[title="HTML Preview"]')
    await expect(iframe).toHaveAttribute('sandbox', '')
    const content = iframe.contentFrame()
    await expect(content.getByRole('heading', { name: '合成ニュース速報' })).toBeVisible()
    const box = (await iframe.boundingBox())!
    expect(box.width).toBeLessThan(610)
    await expect(content.locator('details')).toHaveCount(1150)
    await expect(content.getByRole('heading', { name: '11月24日', exact: true })).toHaveCSS('color', 'rgb(10, 45, 100)')
    await content.getByRole('link', { name: '11月24日へ' }).click()
    await expect.poll(() => content.locator('body').evaluate(() => location.hash)).toBe('#date-24')
    await expect.poll(() => content.locator('#date-24').evaluate(element => {
      const rect = element.getBoundingClientRect()
      return rect.bottom > 0 && rect.top < innerHeight && scrollY > 1000
    })).toBe(true)
    const summary = content.locator('summary').filter({ hasText: /^記事 1081$/ })
    await summary.click()
    await expect(summary.locator('..')).toHaveAttribute('open', '')
    await expect(content.getByText('記事の本文 1081', { exact: false })).toBeVisible()
    const isolated = await content.locator('body').evaluate(body => {
      let parentReadable = false
      try { parentReadable = Boolean(parent.document.body) } catch { /* sandbox */ }
      return { parentReadable, ipc: typeof window.egomemo, executed: body.hasAttribute('data-script-ran'), origin: self.origin }
    })
    expect(isolated).toEqual({ parentReadable: false, ipc: 'undefined', executed: false, origin: 'null' })
    await expect(content.locator('#external')).not.toHaveAttribute('href', /./)
    expect(requests).toBe(0)
    await page.screenshot({ path: testInfo.outputPath('html-preview.png'), animations: 'disabled' })
    await chooseFile(app, quiz)
    // Dispatch through the desktop window so Electron receives the shortcut
    // even while the isolated report frame has keyboard focus.
    await app.evaluate(({ BrowserWindow }) => {
      const contents = BrowserWindow.getAllWindows()[0].webContents
      const modifiers = [process.platform === 'darwin' ? 'meta' as const : 'control' as const]
      contents.sendInputEvent({ type: 'keyDown', keyCode: 'O', modifiers })
      contents.sendInputEvent({ type: 'keyUp', keyCode: 'O', modifiers })
    })
    await expect(active(page)).toHaveAttribute('aria-label', 'クイズ.htm')
    const quizFrame = active(page).locator('iframe[title="HTML Preview"]').contentFrame()
    await quizFrame.getByRole('link', { name: 'クイズへ' }).click()
    await expect.poll(() => quizFrame.locator('body').evaluate(() => location.hash)).toBe('#quiz')
    await quizFrame.getByText('正解を表示', { exact: true }).click()
    await expect(quizFrame.getByText('正解はローカル保存です。')).toBeVisible()
    expect(requests).toBe(0)
  } finally { await new Promise<void>(resolve => server.close(() => resolve())) }
})

test('syncs between windows and retains external conflicts until the user resolves them', async ({ egomemo }) => {
  const { app, page, root } = egomemo
  const file = join(root, '同期.md')
  await writeFile(file, '# 初回\n')
  await openFile(page, '同期.md')
  const pending = app.waitForEvent('window')
  await page.keyboard.press(mod + '+Shift+n')
  const other = await pending
  await openFile(other, '同期.md')
  await source(page).fill('# 二つのペインで共有\n')
  await expect(source(other)).toContainText('二つのペインで共有')
  await expect.poll(() => readFile(file, 'utf8')).toBe('# 二つのペインで共有\n')
  const settings = page.getByRole('button', { name: 'Settings', exact: true })
  await settings.click()
  const dialog = page.getByRole('dialog', { name: '設定' })
  await dialog.getByRole('button', { name: 'エディタ', exact: true }).click()
  await dialog.getByRole('checkbox', { name: '入力を停止すると自動保存' }).uncheck()
  await dialog.getByRole('button', { name: '保存', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await source(page).fill('# アプリ内の続き\n')
  await expect(source(page)).toContainText('アプリ内の続き')
  await expect(source(other)).toContainText('アプリ内の続き')
  await writeFile(file, '# 外部の最新版\n')
  await expect(active(page).getByRole('alert')).toContainText('This note changed on disk while you were editing')
  expect(await readFile(file, 'utf8')).toBe('# 外部の最新版\n')
  await mode(page, 'Reload from disk').click()
  await expect(source(page)).toContainText('外部の最新版')
  await expect(source(other)).toContainText('外部の最新版')
})

test('finds notes and restores a trashed nested file without exposing symlinks', async ({ egomemo }) => {
  const { page, root } = egomemo
  await mkdir(join(root, '資料'))
  await writeFile(join(root, '資料', '保管.md'), '# 保管メモ\n\n固有の検索語を含む記録。\n')
  await symlink(join(root, '資料', '保管.md'), join(root, '別名.md'))
  await expect(tree(page).getByRole('button', { name: '別名.md', exact: true })).toHaveCount(0)
  await page.keyboard.press(mod + '+p')
  const quick = page.getByRole('dialog', { name: 'Find Files' })
  await quick.getByRole('textbox').fill('保管 ext:md')
  await quick.getByRole('button', { name: /保管\.md/ }).click()
  await expect(source(page)).toContainText('固有の検索語')
  await page.keyboard.press(mod + '+Shift+f')
  const search = page.getByRole('dialog', { name: 'Search Notes' })
  await search.getByRole('textbox', { name: 'Search query' }).fill('固有の検索語')
  await search.locator('.hit').getByText('固有の検索語', { exact: true }).click()
  await expect.poll(() => source(page).evaluate(() => getSelection()?.toString())).toContain('固有の検索語')
  await tree(page).getByRole('button', { name: '資料', exact: true }).click()
  await tree(page).getByRole('button', { name: '保管.md', exact: true }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: '削除', exact: true }).click()
  await expect(tree(page).getByRole('button', { name: '保管.md', exact: true })).toHaveCount(0)
  await page.getByRole('button', { name: 'Trash', exact: true }).click()
  await page.getByRole('dialog', { name: 'ゴミ箱' }).getByRole('button', { name: '復元', exact: true }).click()
  await expect(page.getByText('ゴミ箱は空です')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(tree(page).getByRole('button', { name: '保管.md', exact: true })).toBeVisible()
  expect(await readFile(join(root, '資料', '保管.md'), 'utf8')).toContain('固有の検索語')
})

test('keeps legacy and same-named originals unchanged through import, editing, restart, export, move and delete', async ({ egomemo }) => {
  const { app, profile, root, output, temp, launch, chooseFile } = egomemo
  const firstDir = join(temp, 'legacy-source')
  const secondDir = join(temp, 'another-source')
  const firstPath = join(firstDir, 'A.md')
  const secondPath = join(secondDir, 'A.md')
  const firstBytes = Buffer.from('\uFEFF# First original\r\n\r\nKeep these bytes.\r\n')
  const secondBytes = Buffer.from('# Second original\n\nThe other A.md.\n')
  await Promise.all([mkdir(firstDir), mkdir(secondDir)])
  await Promise.all([writeFile(firstPath, firstBytes), writeFile(secondPath, secondBytes)])
  await app.close()
  // PR #1 kept a folder grant and an absolute path directly in the pane.
  await rm(root, { recursive: true, force: true })
  const legacy = makeWorkspace(false)
  const legacyTab = legacy.tabs[0]
  const oldPane = legacyTab.panes[0]
  oldPane.content = { kind: 'file', path: firstPath, mode: 'source' }
  legacy.tabs[0] = splitPane({ ...legacyTab, title: 'Legacy layout' }, oldPane.id, 'bottom')
  legacy.tabs[0].active = oldPane.id
  legacy.explorer = { visible: false, width: 296, expanded: [firstDir], selected: firstPath }
  await writeFile(join(profile, 'session.json'), JSON.stringify([{
    id: crypto.randomUUID(), root: firstDir, files: [firstPath], dirs: [],
    workspace: legacy, explorers: { [firstDir]: legacy.explorer }, maximized: false, fullscreen: false,
  }]))
  await writeFile(join(profile, 'settings.json'), JSON.stringify({ ...defaultSettings, mode: 'source', defaultRoot: firstDir }))
  const migrated = await launch()
  const page = migrated.page
  await expect(page.getByRole('tab', { name: 'Legacy layout' })).toBeVisible()
  await tabCount(page, 2)
  await expect(page.getByRole('complementary')).toHaveCount(0)
  await expect(source(page)).toBeFocused()
  await page.keyboard.insertText('# A fresh note')
  await expect.poll(() => readFile(join(root, 'Untitled.md'), 'utf8')).toBe('# A fresh note')
  await expect(page.evaluate(path => window.egomemo.request('edit', { path, base: 0, content: 'Outside the library' }), firstPath))
    .rejects.toThrow(/Notes library/)
  expect(await readFile(firstPath)).toEqual(firstBytes)

  await page.getByRole('button', { name: 'Toggle Explorer' }).click()
  await expect(page.getByRole('complementary', { name: 'Explorer' })).toBeVisible()
  await chooseFile(migrated.app, firstPath)
  await importViaExplorer(page)
  await expect(active(page)).toHaveAttribute('aria-label', 'A.md')
  expect(await readFile(join(root, 'A.md'))).toEqual(firstBytes)
  await chooseFile(migrated.app, secondPath)
  await importViaExplorer(page)
  await expect(active(page)).toHaveAttribute('aria-label', 'A 2.md')
  expect(await readFile(join(root, 'A 2.md'))).toEqual(secondBytes)

  await openFile(page, 'A.md')
  await mode(page, 'Split Right').click()
  await openFile(page, 'A.md')
  await mode(page, 'Toggle Preview').click()
  const editor = page.locator('[data-pane-id]').filter({ has: page.getByLabel('Source editor').filter({ visible: true }) })
  const preview = page.locator('[data-pane-id]').filter({ has: page.getByLabel('Markdownプレビュー') })
  await expect(preview.getByRole('heading', { name: 'First original' })).toBeVisible()
  await expect(editor.getByRole('button', { name: 'Toggle Preview' })).toHaveAttribute('aria-pressed', 'false')
  const edited = '# Updated copy\n\nOnly the imported note changes.'
  await editor.getByLabel('Source editor').fill(edited)
  await expect.poll(() => readFile(join(root, 'A.md'), 'utf8')).toBe(edited.replaceAll('\n', '\r\n'))
  await expect(preview.getByRole('heading', { name: 'Updated copy' })).toBeVisible()
  await expect(preview.getByRole('button', { name: 'Toggle Preview' })).toHaveAttribute('aria-pressed', 'true')
  expect(await readFile(join(root, 'A 2.md'))).toEqual(secondBytes)

  await page.getByRole('button', { name: 'Notes', exact: true }).click()
  await page.getByRole('button', { name: 'New Folder', exact: true }).click()
  const folder = page.getByRole('dialog', { name: '新しいフォルダ名' })
  await folder.getByRole('textbox').fill('Archive')
  await folder.getByRole('button', { name: '保存' }).click()
  await tree(page).getByRole('button', { name: 'A.md', exact: true }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: '移動', exact: true }).click()
  const move = page.getByRole('dialog', { name: '移動先のフォルダ（相対パス）' })
  await move.getByRole('textbox').fill('Archive')
  await move.getByRole('button', { name: '保存' }).click()
  const moved = join(root, 'Archive', 'A.md')
  await expect.poll(() => readFile(moved, 'utf8').catch(() => '')).toContain('Updated copy')
  await expect(editor.getByLabel('Source editor')).toContainText('Updated copy')
  await expect(preview.getByRole('heading', { name: 'Updated copy' })).toBeVisible()

  await tree(page).getByRole('button', { name: 'A 2.md', exact: true }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: '削除', exact: true }).click()
  await expect(tree(page).getByRole('button', { name: 'A 2.md', exact: true })).toHaveCount(0)
  await expect(readFile(join(root, 'A 2.md'))).rejects.toMatchObject({ code: 'ENOENT' })
  await migrated.app.close()
  const restored = await launch()
  await tabCount(restored.page, 3)
  await expect(restored.page.getByRole('heading', { name: 'Updated copy' })).toBeVisible()
  await expect(restored.page.getByLabel('Source editor')).toContainText('Updated copy')
  await restored.page.getByRole('region', { name: 'A.md', exact: true }).first().getByRole('button', { name: 'Export .md' }).click()
  await expect(restored.page.getByText('Exported 1 note', { exact: true })).toBeVisible()
  expect(await readFile(join(output, 'A.md'))).toEqual(await readFile(moved))
  expect(await readFile(firstPath)).toEqual(firstBytes)
  expect(await readFile(secondPath)).toEqual(secondBytes)
})

test('imports folder contents into Notes and can create notes both inside and at the top level', async ({ egomemo }) => {
  const { app, page, root, temp, chooseFile } = egomemo
  const sourceFolder = join(temp, 'Projects')
  await mkdir(join(sourceFolder, 'nested'), { recursive: true })
  await writeFile(join(sourceFolder, 'nested', 'plan.md'), '# Imported folder\n')
  await chooseFile(app, sourceFolder)
  await importViaExplorer(page, 'Folder')
  await expect(tree(page).getByRole('button', { name: 'nested', exact: true })).toBeVisible()
  await page.getByRole('complementary').getByRole('button', { name: 'New Note' }).click()
  await expect(active(page)).toHaveAttribute('aria-label', 'Untitled.md')
  await source(page).fill('# A managed project note')
  await expect.poll(() => readFile(join(root, 'Projects', 'Untitled.md'), 'utf8')).toBe('# A managed project note')
  await page.getByRole('button', { name: 'Notes', exact: true }).click()
  await page.getByRole('complementary').getByRole('button', { name: 'New Note' }).click()
  await expect(active(page)).toHaveAttribute('aria-label', 'Untitled 2.md')
  await source(page).fill('# A top-level note')
  await expect.poll(() => readFile(join(root, 'Untitled 2.md'), 'utf8')).toBe('# A top-level note')
  expect(await readFile(join(root, 'Projects', 'nested', 'plan.md'), 'utf8')).toBe('# Imported folder\n')
  await expect(readFile(join(sourceFolder, 'Untitled.md'))).rejects.toMatchObject({ code: 'ENOENT' })
})

for (const editorMode of ['source', 'rich'] as const) {
  test.describe('pane swap in ' + editorMode, () => {
    test.use({ editorMode })

    test('keeps keyboard input at the same caret and preserves the PDF page', async ({ egomemo }) => {
      const { page, root } = egomemo
      await writeFile(join(root, 'Reference.pdf'), pdfFixture(7))
      await mode(page, 'Split Right').click()
      await openFile(page, 'Reference.pdf')
      const note = page.getByRole('region', { name: 'Untitled.md', exact: true })
      const pdf = page.getByRole('region', { name: 'Reference.pdf', exact: true })
      const editor = note.locator(editorMode === 'source' ? '.cm-content' : '.tiptap')
      const pageNumber = pdf.locator('.page-number')
      await expect(pdf.locator('.pdf-page canvas')).toBeVisible()
      await pageNumber.fill('7')
      await expect(pdf.locator('.pdf-page canvas')).toHaveAttribute('aria-label', /7$/)
      const originalX = (await note.boundingBox())!.x
      const swap = (from: typeof note, to: typeof note) =>
        from.locator('.pane-name').dragTo(to.locator('.pane-body'), { targetPosition: { x: 120, y: 160 } })

      await editor.fill('hello world')
      // Leave the caret between the words without using an editor-internal API.
      for (let i = 0; i < 6; i++) await page.keyboard.press('ArrowLeft')
      await swap(note, pdf)
      await expect.poll(async () => (await note.boundingBox())!.x).toBeGreaterThan(originalX)
      await page.keyboard.type('XYZ')
      await expect(editor).toHaveText('helloXYZ world')
      await expect(pdf.locator('.pdf-page canvas')).toHaveAttribute('aria-label', /7$/)

      // Starting a drag in the other pane must still follow the focused note.
      await swap(pdf, note)
      await expect.poll(async () => (await note.boundingBox())!.x).toBe(originalX)
      await page.keyboard.type('!')
      await expect(editor).toHaveText('helloXYZ! world')

      // A previously focused note must not steal focus from a non-editor.
      await pageNumber.focus()
      await expect(pageNumber).toBeFocused()
      await swap(note, pdf)
      await expect.poll(async () => (await note.boundingBox())!.x).toBeGreaterThan(originalX)
      await expect(editor).not.toBeFocused()
      await expect(pdf.locator('.pdf-page canvas')).toHaveAttribute('aria-label', /7$/)
    })
  })
}

test('swaps panes by drag and routes a trusted external HTML file drop to the target pane', async ({ egomemo }, testInfo) => {
  const { app, page, root, temp, output } = egomemo
  const report = join(temp, 'Report.html')
  const original = '<!doctype html><h1>A local report</h1>'
  await writeFile(report, original)
  await writeFile(join(root, 'Reference.md'), '# A second pane')
  await source(page).fill('# Workspace review\n\nDrag either pane by its title.')
  await mode(page, 'Split Right').click()
  await openFile(page, 'Reference.md')
  const first = page.getByRole('region', { name: 'Untitled.md', exact: true })
  const second = page.getByRole('region', { name: 'Reference.md', exact: true })
  const firstId = await first.getAttribute('data-pane-id')
  const secondId = await second.getAttribute('data-pane-id')
  const order = () => page.locator('[data-pane-id]').evaluateAll(panes => panes.map(pane => ({ id: (pane as HTMLElement).dataset.paneId,
    x: pane.getBoundingClientRect().x, y: pane.getBoundingClientRect().y })).sort((a, b) => a.y - b.y || a.x - b.x).map(pane => pane.id))
  expect(await order()).toEqual([firstId, secondId])
  const sideBySide = (await second.boundingBox())!
  await first.locator('.pane-name').dragTo(second, { targetPosition: { x: sideBySide.width / 2, y: sideBySide.height - 12 } })
  await expect(page.getByRole('separator', { name: 'Pane height' })).toHaveCount(1)
  await expect.poll(order).toEqual([secondId, firstId])
  const stacked = (await second.boundingBox())!
  await first.locator('.pane-name').dragTo(second, { targetPosition: { x: 12, y: stacked.height / 2 } })
  await expect(page.getByRole('separator', { name: 'Pane width' })).toHaveCount(1)
  await expect.poll(order).toEqual([firstId, secondId])
  await first.locator('.pane-name').dragTo(second.locator('.pane-body'))
  await expect.poll(order).toEqual([secondId, firstId])
  const target = first.locator('.pane-body')
  const box = (await target.boundingBox())!
  const cdp = await page.context().newCDPSession(page)
  const replaced = page.locator('[data-pane-id="' + firstId + '"]')
  // A drop from Finder can arrive while the target window lacks keyboard focus.
  await app.evaluate(({ BrowserWindow }) => {
    Object.defineProperty(BrowserWindow.getAllWindows()[0], 'isFocused', { value: () => false, configurable: true })
  })
  try {
    // CDP passes a real filesystem path on a trusted browser input event.
    // An in-page File or DataTransfer would not exercise Electron's file boundary.
    const data = { items: [], files: [report], dragOperationsMask: 1 }
    const x = box.x + 80
    const y = box.y + 95
    for (const type of ['dragEnter', 'dragOver', 'drop'] as const) {
      await cdp.send('Input.dispatchDragEvent', { type, x, y, data })
    }
    await expect(replaced).toHaveAttribute('aria-label', 'Report.html')
  } finally {
    await app.evaluate(({ BrowserWindow }) => Reflect.deleteProperty(BrowserWindow.getAllWindows()[0], 'isFocused'))
    await cdp.detach()
  }
  await expect(replaced.frameLocator('iframe').getByRole('heading', { name: 'A local report' })).toBeVisible()
  await expect(second.getByLabel('Source editor')).toContainText('A second pane')
  expect(await order()).toEqual([secondId, firstId])
  expect(await readFile(join(root, 'Report.html'), 'utf8')).toBe(original)
  expect(await readFile(report, 'utf8')).toBe(original)
  await page.screenshot({ path: testInfo.outputPath('managed-notes.png'), animations: 'disabled' })

  const existing = join(output, 'Report.html')
  await writeFile(existing, 'Existing file in the export folder')
  await replaced.getByLabel('Pane options', { exact: true }).click()
  await replaced.getByRole('button', { name: 'Export Copy', exact: true }).click()
  await expect(page.getByText('Exported a copy.', { exact: true })).toBeVisible()
  expect(await readFile(join(output, 'Report 2.html'), 'utf8')).toBe(original)
  expect(await readFile(existing, 'utf8')).toBe('Existing file in the export folder')

  const followUp = join(temp, 'Follow-up.htm')
  await writeFile(followUp, '<h1>Follow-up report</h1>')
  await app.evaluate(({ app }, path) => app.emit('open-file', { preventDefault() {} }, path), followUp)
  await expect(replaced).toHaveAttribute('aria-label', 'Follow-up.htm')
  await expect(replaced.frameLocator('iframe').getByRole('heading', { name: 'Follow-up report' })).toBeVisible()
  expect(await readFile(join(root, 'Follow-up.htm'), 'utf8')).toBe('<h1>Follow-up report</h1>')
})

test('keeps standalone Mermaid preview mode per pane and refreshes the other pane after autosave', async ({ egomemo }) => {
  const { page, root } = egomemo
  const path = join(root, 'Flow.mmd')
  await writeFile(path, 'flowchart LR\n  A[Draft] --> B[Review]')
  await openFile(page, 'Flow.mmd')
  await expect(mode(page, 'Toggle Preview')).toHaveAttribute('aria-pressed', 'true')
  await expect(active(page).getByRole('img', { name: 'Mermaid の図' })).toBeVisible()
  await mode(page, 'Toggle Preview').click()
  await expect(source(page)).toHaveText(/Draft/)
  await expect(mode(page, 'Toggle Preview')).toHaveAttribute('aria-pressed', 'false')
  await mode(page, 'Split Right').click()
  await openFile(page, 'Flow.mmd')
  const preview = active(page).getByRole('img', { name: 'Mermaid の図' })
  await expect(preview).toBeVisible()
  const diagramBefore = await preview.getAttribute('src')
  const editor = page.getByLabel('Source editor')
  const edited = 'flowchart LR\n  A[Notes] --> B[Export]'
  await editor.fill(edited)
  await expect.poll(() => readFile(path, 'utf8')).toBe(edited)
  const diagram = page.getByRole('img', { name: 'Mermaid の図' })
  await expect(diagram).toBeVisible()
  await expect(diagram).not.toHaveAttribute('src', diagramBefore!)
  const previewPane = page.locator('[data-pane-id]').filter({ has: diagram })
  const frame = previewPane.locator('.diagram-standalone')
  await expect(frame).toHaveCSS('border-top-width', '0px')
  await expect.poll(async () => Math.abs((await frame.boundingBox())!.height - (await previewPane.locator('.pane-body').boundingBox())!.height)).toBeLessThan(2)
  const wide = 'flowchart LR\n' + Array.from({ length: 16 }, (_, i) => `  N${i}[Milestone ${i}] --> N${i + 1}[Milestone ${i + 1}]`).join('\n')
  await editor.fill(wide)
  await expect.poll(() => readFile(path, 'utf8')).toBe(wide)
  await expect.poll(async () => diagram.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(1000)
  const viewport = frame.getByRole('region', { name: 'Mermaid 図の表示領域' })
  expect((await diagram.boundingBox())!.width).toBeLessThan((await viewport.boundingBox())!.width)
  await frame.getByRole('button', { name: '拡大', exact: true }).click()
  await expect.poll(() => viewport.evaluate(host => host.scrollWidth - host.clientWidth)).toBeGreaterThan(0)
  const bounds = (await viewport.boundingBox())!
  await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2)
  await page.mouse.down()
  await page.mouse.move(bounds.x + bounds.width / 2 - 46, bounds.y + bounds.height / 2)
  await page.mouse.up()
  await expect.poll(() => viewport.evaluate(host => host.scrollLeft)).toBeGreaterThan(0)
  await frame.getByRole('button', { name: '表示をリセット', exact: true }).click()
  await expect.poll(() => viewport.evaluate(host => [host.scrollLeft, host.scrollWidth - host.clientWidth])).toEqual([0, 0])
})

test.describe('a fresh formatted editor', () => {
  test.use({ editorMode: 'rich' })

  test('pastes a long Mermaid sequence into a new Markdown note and opens the full diagram with the eye button', async ({ egomemo }, testInfo) => {
    const { app, page, root, output } = egomemo
    const lastMessage = 'Archive the final synthetic review'
    const input = ['', '', '~~~mermaid', 'sequenceDiagram', '  participant N as Notes', '  participant R as Review queue',
      '  participant A as Archive', ...Array.from({ length: 19 }, (_, i) => `  N->>R: Check synthetic milestone ${i + 1}`),
      '  R-->>A: ' + lastMessage, '~~~', '', ''].join('\n')
    await page.getByRole('button', { name: 'New Note', exact: true }).click()
    const note = page.getByRole('region', { name: 'Untitled 2.md', exact: true })
    const formatted = note.getByRole('textbox', { name: 'リッチテキストエディタ' })
    await expect(formatted).toBeFocused()
    await app.evaluate(({ clipboard }, text) => clipboard.writeText(text), input)
    await page.keyboard.press(mod + '+v')
    const path = join(root, 'Untitled 2.md')
    await expect.poll(() => readFile(path)).toEqual(Buffer.from(input))

    const eye = note.getByRole('button', { name: 'Toggle Preview' })
    await eye.click()
    await tabCount(page, 1)
    await expect(eye).toHaveAttribute('aria-pressed', 'true')
    const viewport = note.getByRole('region', { name: 'Mermaid 図の表示領域' })
    const image = viewport.getByRole('img', { name: 'Mermaid の図' })
    await expect(image).toBeVisible()
    await expect(note.getByLabel('Markdownプレビュー')).toHaveCount(0)
    const width = (await note.locator('.pane-body').boundingBox())!.width
    expect((await viewport.boundingBox())!.width).toBeCloseTo(width, 0)
    expect((await image.boundingBox())!.width).toBeLessThan(width)
    const scrollable = await viewport.evaluate(host => host.scrollHeight - host.clientHeight)
    expect(scrollable).toBeGreaterThan(300)
    await page.screenshot({ path: testInfo.outputPath('mermaid-sequence-top.png'), animations: 'disabled' })
    await viewport.hover()
    await page.mouse.wheel(0, scrollable + 200)
    await expect.poll(() => viewport.evaluate(host => host.scrollHeight - host.clientHeight - host.scrollTop)).toBeLessThan(2)
    await page.screenshot({ path: testInfo.outputPath('mermaid-sequence-bottom.png'), animations: 'disabled' })

    await note.getByRole('button', { name: 'SVG', exact: true }).click()
    await expect.poll(() => readFile(join(output, 'Untitled 2.svg'), 'utf8').catch(() => '')).toContain(lastMessage)
    await note.getByRole('button', { name: 'PNG', exact: true }).click()
    await expect.poll(async () => (await readFile(join(output, 'Untitled 2.png')).catch(() => Buffer.alloc(0))).subarray(0, 8))
      .toEqual(png.subarray(0, 8))
    await eye.click()
    await expect(formatted).toBeFocused()
    await expect(formatted).toContainText(lastMessage)
    expect(await readFile(path)).toEqual(Buffer.from(input))

    await note.getByLabel('Pane options').click()
    await note.getByRole('button', { name: '右にプレビュー', exact: true }).click()
    const other = active(page)
    const synced = other.getByRole('img', { name: 'Mermaid の図' })
    await expect(synced).toBeVisible()
    const oldImage = await synced.getAttribute('src')
    const editable = page.getByRole('region', { name: 'Untitled 2.md', exact: true }).first()
    await editable.getByRole('button', { name: 'Toggle Markdown Source' }).click()
    const edited = input.replace(lastMessage, 'Archive the revised review')
    await expect(source(page)).toBeFocused()
    await app.evaluate(({ clipboard }, text) => clipboard.writeText(text), edited)
    await page.keyboard.press(mod + '+a')
    await page.keyboard.press(mod + '+v')
    await expect.poll(() => readFile(path, 'utf8')).toBe(edited)
    const previewPane = page.locator('[data-pane-id]').filter({ has: page.getByRole('region', { name: 'Mermaid 図の表示領域' }) })
    const updated = previewPane.getByRole('img', { name: 'Mermaid の図' })
    await expect(updated).not.toHaveAttribute('src', oldImage!)
    await expect(updated).toBeVisible()

    const mixed = '# Review notes\n\nSome prose above the diagrams.\n' + edited
      + '~~~mermaid\nflowchart LR\n  A --> B\n~~~\n\nFinal paragraph.'
    await source(page).fill(mixed)
    const markdown = page.getByLabel('Markdownプレビュー')
    await expect(markdown.getByRole('heading', { name: 'Review notes' })).toBeVisible()
    await expect(markdown.getByText('Final paragraph.')).toBeVisible()
    await expect(markdown.getByRole('img', { name: 'Mermaid の図' })).toHaveCount(2)
    expect(await markdown.getByRole('region', { name: 'Mermaid 図の表示領域' }).count()).toBe(0)
  })

  test('formats typing in place, retains focus and Undo, and keeps Markdown and a second preview in sync', async ({ egomemo }, testInfo) => {
    const { app, page, root, temp, chooseFile, launch } = egomemo
    const note = page.getByRole('region', { name: 'Untitled.md', exact: true })
    const formatted = note.getByRole('textbox', { name: 'リッチテキストエディタ' })
    await expect(formatted).toBeFocused()
    await page.screenshot({ path: testInfo.outputPath('notes-start.png'), animations: 'disabled' })
    await page.keyboard.type('# ')
    await expect(formatted.locator('h1')).toHaveCount(1)
    const ime = await page.context().newCDPSession(page)
    try {
      await ime.send('Input.imeSetComposition', { text: 'かいぎ', selectionStart: 3, selectionEnd: 3 })
      await ime.send('Input.insertText', { text: '会議' })
    } finally { await ime.detach() }
    await page.keyboard.type(' notes')
    await expect(formatted.locator('h1')).toHaveText('会議 notes')
    await page.keyboard.press('Enter')
    await page.keyboard.type('**bold**')
    await expect(formatted.locator('strong')).toHaveText('bold')
    await page.keyboard.type(' continues')
    await page.keyboard.press('Enter')
    await page.keyboard.type('- item')
    await expect(formatted.locator('ul li')).toHaveText('item')
    await expect(formatted).toBeFocused()
    const path = join(root, 'Untitled.md')
    const expected = '# 会議 notes\n\n**bold** continues\n\n- item'
    await expect.poll(() => readFile(path, 'utf8')).toBe(expected)

    await note.getByLabel('Pane options').click()
    await note.getByRole('button', { name: '右にプレビュー' }).click()
    const preview = page.getByLabel('Markdownプレビュー')
    await expect(preview.getByRole('heading', { name: '会議 notes' })).toBeVisible()
    const lastItem = formatted.locator('ul li p')
    await lastItem.click()
    await lastItem.evaluate(node => window.getSelection()!.collapse(node.firstChild, node.textContent!.length))
    await page.keyboard.type(' temporary')
    await expect(preview).toContainText('temporary')
    await expect.poll(() => readFile(path, 'utf8')).toContain('temporary')

    const sourceToggle = page.getByRole('region', { name: 'Untitled.md', exact: true }).first()
      .getByRole('button', { name: 'Toggle Markdown Source' })
    await sourceToggle.click()
    await expect(source(page)).toBeFocused()
    await expect(source(page)).toContainText('**bold**')
    await sourceToggle.click()
    await expect(formatted).toBeFocused()
    await mode(page, '取り消す').click()
    await expect(preview).not.toContainText('temporary')
    await expect.poll(() => readFile(path, 'utf8')).toBe(expected)
    await mode(page, 'Toggle Preview').click()
    await expect(formatted).toHaveCount(0)
    await mode(page, 'Toggle Preview').click()
    await expect(formatted).toBeFocused()
    await expect(formatted.locator('strong')).toHaveText('bold')

    const fence = String.fromCharCode(96).repeat(3)
    const original = ['既存の見出し', '==============', '', '+ __形式を保持__', '', fence + 'mermaid', 'graph TD; A --> B', fence,
      '', '<raw-note>独自の記法</raw-note>', '', 'Last line', ''].join('\r\n')
    const imported = join(temp, 'Raw.md')
    await writeFile(imported, original)
    await chooseFile(app, imported)
    await importViaExplorer(page)
    await expect(active(page).getByRole('textbox').getByText('既存の見出し')).toBeVisible()
    const toggle = mode(page, 'Toggle Markdown Source')
    await toggle.click()
    await expect(source(page)).toContainText('<raw-note>独自の記法</raw-note>')
    await toggle.click()
    await expect(active(page).getByRole('textbox')).toBeFocused()
    await app.close()
    expect(await readFile(join(root, 'Raw.md'))).toEqual(Buffer.from(original))
    const restored = await launch()
    const last = active(restored.page).getByRole('textbox').getByText('Last line', { exact: true })
    await last.click()
    // Choose the end of the short paragraph independently of OS line navigation.
    await last.evaluate(node => window.getSelection()!.collapse(node.firstChild, node.textContent!.length))
    await restored.page.keyboard.type(' updated')
    await expect.poll(() => readFile(join(root, 'Raw.md'), 'utf8')).toBe(original.replace('Last line', 'Last line updated'))
    expect(await readFile(imported, 'utf8')).toBe(original)
  })
})

test('dismisses app popovers on one outside click and Escape, and keeps menu buttons usable', async ({ egomemo }) => {
  const { app, page, temp, chooseFile } = egomemo
  const explorer = page.getByRole('complementary', { name: 'Explorer' })
  const menu = explorer.getByLabel('Import', { exact: true })
  await menu.click()
  await expect(explorer.getByRole('button', { name: 'Import Files…' })).toBeVisible()
  await source(page).click()
  await expect(explorer.getByRole('button', { name: 'Import Files…' })).toHaveCount(0)
  await expect(source(page)).toBeFocused()
  const paneMenu = active(page).getByLabel('Pane options')
  await paneMenu.click()
  await expect(active(page).getByRole('button', { name: 'リッチテキスト' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(active(page).getByRole('button', { name: 'リッチテキスト' })).toHaveCount(0)
  await expect(paneMenu).toBeFocused()
  await page.getByLabel('ワークスペースタブの操作').click()
  await expect(page.getByRole('button', { name: 'タブ名を変更' })).toBeVisible()
  await menu.click()
  await expect(page.getByRole('button', { name: 'タブ名を変更' })).toHaveCount(0)
  const file = join(temp, 'From menu.md')
  await writeFile(file, '# Imported after opening the menu')
  await chooseFile(app, file)
  await explorer.getByRole('button', { name: 'Import Files…' }).click()
  await expect(source(page)).toContainText('Imported after opening the menu')
  await mode(page, 'Toggle Markdown Source').click()
  await mode(page, '文字色').click()
  await expect(active(page).getByLabel('文字色 HEX')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(active(page).getByLabel('文字色 HEX')).toHaveCount(0)
})

test('docks a live terminal into a five-pane layout, resizes it, and restores the layout on restart', async ({ egomemo }) => {
  const { app, page, root, launch } = egomemo
  await source(page).fill('# Keep this editor')
  const note = page.getByRole('region', { name: 'Untitled.md', exact: true })
  const editor = (await note.getByLabel('Source editor').elementHandle())!
  await page.getByRole('complementary', { name: 'Explorer' }).getByRole('button', { name: 'Open Terminal' }).click()
  await readyTerminal(app, page)
  const terminal = page.getByRole('region', { name: 'Terminal', exact: true })
  const terminalHost = (await terminal.getByLabel('Terminal pane').elementHandle())!
  await page.keyboard.type("layout_word='retained'")
  await page.keyboard.press('Enter')
  for (const [index, direction] of ['Split Down', 'Split Right', 'Split Down'].entries()) {
    const name = `Panel ${index}.txt`
    await writeFile(join(root, name), `Pane ${index}`)
    await mode(page, direction).click()
    await openFile(page, name)
  }
  await tabCount(page, 5)
  const before = (await note.boundingBox())!
  await terminal.locator('.pane-name').dragTo(note, { targetPosition: { x: before.width / 2, y: 9 } })
  await expect.poll(async () => (await terminal.boundingBox())!.x).toBe(before.x)
  await expect.poll(async () => (await note.boundingBox())!.y).toBeGreaterThan((await terminal.boundingBox())!.y)
  await expect(page.getByRole('separator', { name: /Pane (height|width)/ })).toHaveCount(4)
  await expect(note.getByLabel('Source editor')).toContainText('Keep this editor')
  expect(await note.getByLabel('Source editor').evaluate((current, previous) => current === previous, editor)).toBe(true)
  expect(await terminal.getByLabel('Terminal pane').evaluate((current, previous) => current === previous, terminalHost)).toBe(true)

  const divider = page.getByRole('separator', { name: 'Pane height' }).first()
  const ratio = await divider.getAttribute('aria-valuenow')
  const rect = (await divider.boundingBox())!
  await page.mouse.move(rect.x + rect.width / 2, rect.y + 2)
  await page.mouse.down()
  await page.mouse.move(rect.x + rect.width / 2, rect.y + 32, { steps: 5 })
  await page.mouse.up()
  await expect(divider).not.toHaveAttribute('aria-valuenow', ratio!)
  await readyTerminal(app, page)
  await page.keyboard.type("printf 'LAYOUT_%s\\n' \"$layout_word\"")
  await page.keyboard.press('Enter')
  await expect(terminal.locator('.xterm-rows')).toContainText('LAYOUT_retained')
  await note.getByLabel('Source editor').click()
  await expect(active(page)).toHaveAttribute('aria-label', 'Untitled.md')
  const splits = (window: Page) => window.getByRole('separator', { name: /Pane (height|width)/ }).evaluateAll(handles =>
    handles.map(handle => [handle.getAttribute('aria-label'), handle.getAttribute('aria-valuenow')]))
  const saved = await splits(page)
  await app.close()
  const reopened = await launch()
  await tabCount(reopened.page, 5)
  await expect(active(reopened.page)).toHaveAttribute('aria-label', 'Untitled.md')
  await expect(source(reopened.page)).toContainText('Keep this editor')
  await expect(reopened.page.getByLabel('Terminal pane')).toBeVisible()
  await expect.poll(() => splits(reopened.page)).toEqual(saved)
  const reopenedNote = reopened.page.getByRole('region', { name: 'Untitled.md', exact: true })
  const reopenedTerminal = reopened.page.getByRole('region', { name: 'Terminal', exact: true })
  expect((await reopenedNote.boundingBox())!.y).toBeGreaterThan((await reopenedTerminal.boundingBox())!.y)
})

test('selects Explorer ranges and disjoint files, restores selected and all, and confirms counted permanent deletions', async ({ egomemo }) => {
  const { app, page, root, output } = egomemo
  const names = ['A.md', 'B.md', 'C.md', 'D.md', 'E.md']
  await Promise.all(names.map(name => writeFile(join(root, name), `# Original ${name}`)))
  const row = (name: string) => tree(page).getByRole('button', { name, exact: true })
  const explorer = page.getByRole('complementary', { name: 'Explorer' })
  await row('A.md').click()
  await row('B.md').click({ modifiers: [mod] })
  await expect(explorer.getByRole('button', { name: 'Move 2 to Trash' })).toBeVisible()
  await row('A.md').click()
  await row('C.md').click({ modifiers: ['Shift'] })
  await expect(explorer.getByRole('button', { name: 'Move 3 to Trash' })).toBeVisible()
  await row('B.md').click({ modifiers: [mod] })
  await row('D.md').click({ modifiers: [mod] })
  await expect(explorer.getByRole('button', { name: 'Export 3 notes' })).toBeVisible()
  await source(page).focus()
  await page.keyboard.press('Backspace')
  await expect(row('A.md')).toBeVisible()
  await expect(row('C.md')).toBeVisible()
  await explorer.getByRole('button', { name: 'Export 3 notes' }).click()
  await expect(page.getByText('Exported 3 notes', { exact: true })).toBeVisible()
  expect(await readFile(join(output, 'D.md'), 'utf8')).toBe('# Original D.md')
  await explorer.getByRole('button', { name: 'Move 3 to Trash' }).click()
  for (const name of ['A.md', 'C.md', 'D.md']) await expect(row(name)).toHaveCount(0)
  await expect(row('B.md')).toBeVisible()
  await explorer.getByRole('button', { name: 'Move E.md to Trash' }).click()
  await expect(row('E.md')).toHaveCount(0)

  await explorer.getByRole('button', { name: 'Trash', exact: true }).click()
  const trash = page.getByRole('dialog', { name: 'ゴミ箱' })
  const checkbox = (name: string) => trash.getByRole('checkbox', { name: name + ' を選択' })
  await checkbox('A.md').check()
  await checkbox('C.md').check()
  // A new file at the original location stays intact even when others can be restored.
  await writeFile(join(root, 'A.md'), '# A newer note')
  await trash.getByRole('button', { name: '選択した項目を復元' }).click()
  await expect(trash.getByRole('alert')).toContainText('A.md')
  await expect(trash.getByRole('alert')).toContainText('同名')
  await expect(checkbox('A.md')).toBeChecked()
  await expect(checkbox('C.md')).toHaveCount(0)
  expect(await readFile(join(root, 'A.md'), 'utf8')).toBe('# A newer note')
  expect(await readFile(join(root, 'C.md'), 'utf8')).toBe('# Original C.md')

  await checkbox('E.md').check()
  await trash.getByRole('button', { name: '選択した項目を完全に削除' }).click()
  await expect(checkbox('E.md')).toHaveCount(0)
  const confirmation = () => app.evaluate(() => (globalThis as typeof globalThis & { e2eLastConfirmation?: string }).e2eLastConfirmation)
  expect(await confirmation()).toContain('2 件')
  await trash.getByRole('button', { name: 'すべて復元' }).click()
  await expect(trash.getByText('ゴミ箱は空です')).toBeVisible()
  expect(await readFile(join(root, 'D.md'), 'utf8')).toBe('# Original D.md')
  await page.keyboard.press('Escape')
  for (const name of ['C.md', 'D.md']) {
    await explorer.getByRole('button', { name: 'Move ' + name + ' to Trash' }).click()
    await expect(row(name)).toHaveCount(0)
  }
  await explorer.getByRole('button', { name: 'Trash', exact: true }).click()
  await app.evaluate(() => { (globalThis as typeof globalThis & { e2eCancelConfirmation?: boolean }).e2eCancelConfirmation = true })
  await trash.getByRole('button', { name: 'ゴミ箱を空にする' }).click()
  await expect(trash.getByRole('button', { name: 'ゴミ箱を空にする' })).toBeEnabled()
  await expect(checkbox('C.md')).toBeVisible()
  expect(await confirmation()).toContain('2 件')
  await app.evaluate(() => { (globalThis as typeof globalThis & { e2eCancelConfirmation?: boolean }).e2eCancelConfirmation = false })
  await trash.getByRole('button', { name: 'ゴミ箱を空にする' }).click()
  await expect(trash.getByText('ゴミ箱は空です')).toBeVisible()
  expect(await confirmation()).toContain('2 件')

  await page.keyboard.press('Escape')
  const parent = join(root, 'Parent')
  await mkdir(parent)
  await writeFile(join(parent, 'Child.md'), '# Original child')
  await row('Parent').click()
  await row('Child.md').click({ modifiers: [mod] })
  await explorer.getByRole('button', { name: 'Move 2 to Trash' }).click()
  await expect(row('Parent')).toHaveCount(0)
  await expect(readFile(join(parent, 'Child.md'))).rejects.toMatchObject({ code: 'ENOENT' })
  await expect(explorer.getByRole('alert')).toHaveCount(0)
  await explorer.getByRole('button', { name: 'Trash', exact: true }).click()
  await expect(checkbox('Parent')).toBeVisible()
  await expect(checkbox('Child.md')).toHaveCount(0)
  await mkdir(parent)
  await writeFile(join(parent, 'Child.md'), '# Existing child')
  await checkbox('Parent').check()
  const restore = trash.getByRole('button', { name: '選択した項目を復元' })
  await restore.click()
  await expect(trash.getByRole('alert')).toContainText('Parent')
  expect(await readFile(join(parent, 'Child.md'), 'utf8')).toBe('# Existing child')
  await rename(parent, join(root, 'Conflicting folder'))
  await restore.click()
  await expect(trash.getByText('ゴミ箱は空です')).toBeVisible()
  expect(await readFile(join(parent, 'Child.md'), 'utf8')).toBe('# Original child')
  expect(await readFile(join(root, 'Conflicting folder', 'Child.md'), 'utf8')).toBe('# Existing child')
})

test('previews presets and custom colors, preserves readable contrast, and saves and resets appearance', async ({ egomemo }) => {
  const { app, page, launch } = egomemo
  async function appearanceDialog(window: Page) {
    await window.getByRole('button', { name: 'Settings', exact: true }).click()
    const dialog = window.getByRole('dialog', { name: '設定' })
    await dialog.getByRole('button', { name: '外観', exact: true }).click()
    return dialog
  }
  const settings = await appearanceDialog(page)
  const presets = settings.getByRole('combobox', { name: 'テーマ', exact: true })
  const sample = settings.getByRole('region', { name: 'テーマのプレビュー' })
  await expect(presets.locator('option')).toHaveCount(6)
  await presets.selectOption('system')
  await page.emulateMedia({ colorScheme: 'light' })
  await expect(sample.locator('.theme-preview-body')).toHaveCSS('background-color', 'rgb(255, 255, 255)')
  await page.emulateMedia({ colorScheme: 'dark' })
  await expect(sample.locator('.theme-preview-body')).toHaveCSS('background-color', 'rgb(28, 31, 38)')
  await presets.selectOption('paper')
  await expect(sample.locator('.theme-preview-body')).toHaveCSS('background-color', 'rgb(255, 249, 237)')
  await settings.getByLabel('背景色', { exact: true }).fill('#10242b')
  await settings.getByLabel('文字色', { exact: true }).fill('#10242b')
  await expect(settings.getByText('コントラストを確保するため', { exact: false })).toBeVisible()
  await settings.getByLabel('文字色', { exact: true }).fill('#f0feff')
  await settings.getByLabel('アクセントカラー', { exact: true }).fill('#ffd280')
  await expect(sample).toHaveCSS('color', 'rgb(240, 254, 255)')
  await expect(sample.locator('u')).toHaveCSS('color', 'rgb(255, 210, 128)')
  await settings.getByRole('button', { name: '保存', exact: true }).click()
  await expect(active(page)).toHaveCSS('background-color', 'rgb(16, 36, 43)')
  await expect(page.getByRole('complementary', { name: 'Explorer' })).toHaveCSS('color', 'rgb(240, 254, 255)')
  await app.close()
  const restored = await launch()
  await expect(active(restored.page)).toHaveCSS('background-color', 'rgb(16, 36, 43)')
  const reopened = await appearanceDialog(restored.page)
  await expect(reopened.getByLabel('背景色', { exact: true })).toHaveValue('#10242b')
  await reopened.getByRole('button', { name: 'テーマを既定値に戻す' }).click()
  await reopened.getByRole('button', { name: '保存', exact: true }).click()
  await expect(active(restored.page)).toHaveCSS('background-color', 'rgb(28, 31, 38)')
})

test('pins and unpins directly next to Trash without opening the note', async ({ egomemo }) => {
  const { page } = egomemo
  const row = tree(page).getByRole('treeitem').filter({ has: page.getByRole('button', { name: 'Untitled.md', exact: true }) })
  const pin = row.getByRole('button', { name: 'Pin Untitled.md', exact: true })
  await expect(pin).toBeVisible()
  await expect(row.getByRole('button', { name: 'Move Untitled.md to Trash', exact: true })).toBeVisible()
  await pin.click()
  await expect(page.locator('.bookmarks').getByRole('button', { name: 'Untitled.md', exact: true })).toBeVisible()
  const unpin = row.getByRole('button', { name: 'Unpin Untitled.md', exact: true })
  await expect(unpin).toHaveAttribute('aria-pressed', 'true')
  await unpin.click()
  await expect(page.locator('.bookmarks')).toHaveCount(0)
})

test('saves a custom template and creates an independent Markdown note', async ({ egomemo }) => {
  const { page, root } = egomemo
  const custom = '# My reusable note\n\n## Details\n'
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  const settings = page.getByRole('dialog', { name: '設定' })
  await settings.getByRole('button', { name: 'テンプレート', exact: true }).click()
  await settings.getByRole('button', { name: '追加', exact: true }).click()
  await settings.getByLabel('テンプレート名', { exact: true }).fill('Reusable')
  await settings.getByLabel('Markdown本文', { exact: true }).fill(custom)
  await settings.getByRole('button', { name: '保存', exact: true }).click()
  await expect(settings).not.toBeVisible()
  await page.getByRole('button', { name: 'New from Template', exact: true }).click()
  const picker = page.getByRole('dialog', { name: 'New from Template' })
  await picker.getByLabel('Template', { exact: true }).selectOption({ label: 'Reusable' })
  await expect(picker.locator('pre')).toHaveText(custom.trim(), { useInnerText: true })
  await picker.getByRole('button', { name: 'Create Note', exact: true }).click()
  await expect(picker).not.toBeVisible()
  await expect.poll(async () => {
    const path = await active(page).locator('.pane-name').getAttribute('title')
    return path ? readFile(path, 'utf8') : ''
  }).toBe(custom)
  expect(await readFile(join(root, 'Untitled.md'), 'utf8')).toBe('')
  await page.getByRole('button', { name: 'New from Template', exact: true }).click()
  await expect(picker.getByRole('option', { name: 'Reusable', exact: true })).toHaveCount(1)
})

for (const editorMode of ['source', 'rich'] as const) {
  test.describe('passage link in ' + editorMode, () => {
    test.use({ editorMode })
    test('copies a link to the selected occurrence, pastes over text, and reveals the passage', async ({ egomemo }) => {
      const { page, root, app, chooseFile, temp } = egomemo
      const target = join(temp, 'Link target.md')
      const quote = '次に読む一節'
      await writeFile(target, '# Linked note\n\n' + quote + '\n\n'
        + Array.from({ length: 45 }, (_, i) => 'Filler ' + i).join('\n\n') + '\n\n**' + quote + '**\n')
      await chooseFile(app, target)
      await importViaExplorer(page)
      await expect(active(page)).toHaveAttribute('aria-label', 'Link target.md')
      await mode(page, 'Toggle Preview').click()
      const selected = active(page).getByRole('article', { name: 'Markdownプレビュー' }).getByText(quote, { exact: true }).last()
      await selected.scrollIntoViewIfNeeded()
      await selected.evaluate(element => {
        const range = document.createRange()
        range.selectNodeContents(element)
        const selection = getSelection()!
        selection.removeAllRanges()
        selection.addRange(range)
      })
      await mode(page, 'Copy Note Link').click()
      await expect.poll(() => app.evaluate(({ clipboard }) => clipboard.readText()))
        .toBe('egomemo-note:Link%20target.md#egomemo-text=1,' + encodeURIComponent(quote))
      const managedTarget = join(root, 'Link target.md')
      await writeFile(managedTarget, 'An added paragraph above.\n\n' + await readFile(managedTarget, 'utf8'))
      await expect(active(page).getByRole('article', { name: 'Markdownプレビュー' }).getByText('An added paragraph above.', { exact: true })).toBeAttached()
      await openFile(page, 'Untitled.md')
      const editor = editorMode === 'source' ? source(page) : active(page).getByRole('textbox', { name: 'リッチテキストエディタ' })
      await editor.focus()
      await page.keyboard.insertText('関連する話')
      await page.keyboard.press(mod + '+a')
      await page.keyboard.press(mod + '+v')
      await expect.poll(async () => (await readFile(join(root, 'Untitled.md'), 'utf8')).trim())
        .toBe('[関連する話](./Link%20target.md#egomemo-text=1,' + encodeURIComponent(quote) + ')')
      await mode(page, 'Toggle Preview').click()
      await active(page).getByRole('button', { name: '関連する話', exact: true }).click()
      await expect(active(page)).toHaveAttribute('aria-label', 'Link target.md')
      await expect.poll(() => page.evaluate(() => [...(CSS.highlights.get('egomemo-passage') ?? [])]
        .map(range => ({ text: range.toString(), inStrong: range.startContainer.parentElement?.tagName === 'STRONG' }))))
        .toEqual([{ text: quote, inStrong: true }])
      await expect(active(page).getByRole('article', { name: 'Markdownプレビュー' }).getByText(quote, { exact: true }).last()).toBeInViewport()
    })
  })
}

for (const editorMode of ['source', 'rich'] as const) {
  test.describe('Mermaid insertion from ' + editorMode, () => {
    test.use({ editorMode })
    test('inserts an editable fence with the button and shortcut', async ({ egomemo }) => {
      const { page, root } = egomemo
      const editor = editorMode === 'source' ? source(page) : active(page).getByRole('textbox', { name: 'リッチテキストエディタ' })
      const button = mode(page, 'Insert Mermaid Block')
      const fence = String.fromCharCode(96).repeat(3)
      const snippet = fence + 'mermaid\n\n' + fence
      const file = join(root, 'Untitled.md')
      await expect(editor).toBeVisible()
      await button.click()
      await expect(editor).toBeFocused()
      await expect.poll(() => readFile(file, 'utf8')).toBe(snippet)
      await page.keyboard.insertText('flowchart LR; A --> B')
      await expect.poll(() => readFile(file, 'utf8')).toBe(fence + 'mermaid\nflowchart LR; A --> B\n' + fence)
      await mode(page, 'Toggle Preview').click()
      await expect(active(page).getByRole('img', { name: 'Mermaid の図' })).toBeVisible()
      await expect(button).toHaveCount(0)
      await mode(page, 'Toggle Preview').click()
      await editor.focus()
      await page.keyboard.press(mod + '+Shift+M')
      await expect(editor).toBeFocused()
      await page.keyboard.insertText('flowchart TD; C --> D')
      await expect.poll(() => readFile(file, 'utf8')).toBe(fence + 'mermaid\nflowchart LR; A --> B\n'
        + fence + '\n\n' + fence + 'mermaid\nflowchart TD; C --> D\n' + fence)
    })
  })
}


test.describe('first launch guide', () => {
  test.use({ library: 'fresh', editorMode: 'rich' })
  test('opens with a real editable guide and does not recreate it after deletion', async ({ egomemo }) => {
    const { app, page, root, profile, launch } = egomemo
    await expect(active(page)).toHaveAttribute('aria-label', welcomeFile)
    const editor = active(page).getByRole('textbox', { name: 'リッチテキストエディタ' })
    await expect(editor.getByRole('heading', { name: 'はじめての egomemo' })).toBeVisible()
    expect(await readFile(join(root, welcomeFile), 'utf8')).toBe(welcomeNote)
    await editor.focus()
    await page.keyboard.press(mod + '+a')
    await page.keyboard.insertText('自分で書いたメモ')
    await expect.poll(async () => (await readFile(join(root, welcomeFile), 'utf8')).trim()).toBe('# 自分で書いたメモ')
    await page.getByRole('button', { name: 'Settings', exact: true }).click()
    const settings = page.getByRole('dialog', { name: '設定' })
    await settings.getByRole('button', { name: '使い方', exact: true }).click()
    await expect(settings.getByRole('heading', { name: 'メモを書く', exact: true })).toBeVisible()
    await expect(settings.getByRole('heading', { name: '別のメモの一節につなぐ' })).toBeAttached()
    await settings.locator('.dialog-actions').getByRole('button', { name: '閉じる', exact: true }).click()
    await expect(settings).not.toBeVisible()
    await app.close()
    const retained = await launch()
    await expect(active(retained.page)).toHaveAttribute('aria-label', welcomeFile)
    await expect(active(retained.page).getByText('自分で書いたメモ')).toBeVisible()
    await retained.app.close()
    await rm(join(root, welcomeFile))
    await rm(join(profile, 'session.json'), { force: true })
    const reopened = await launch()
    await expect(active(reopened.page)).toHaveAttribute('aria-label', 'Untitled.md')
    await expect(reopened.page.getByRole('button', { name: welcomeFile, exact: true })).toHaveCount(0)
    await expect(readFile(join(root, welcomeFile), 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
  })
})

test.describe('existing notes without a welcome marker', () => {
  test.use({ library: 'existing' })
  test('does not add a guide or alter a user note', async ({ egomemo }) => {
    const { page, root } = egomemo
    await expect(active(page)).toHaveAttribute('aria-label', 'Untitled.md')
    expect(await readFile(join(root, 'My own note.md'), 'utf8')).toBe('# A personal note')
    await expect(readFile(join(root, welcomeFile), 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
  })
})

test('the secret shortcut hint is folded into Settings Help on Mac', async ({ egomemo: { page } }) => {
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  const settings = page.getByRole('dialog', { name: '設定' })
  await settings.getByRole('button', { name: '使い方', exact: true }).click()
  const margin = settings.getByText('余白のメモ', { exact: true })
  if (process.platform !== 'darwin') {
    await expect(margin).toHaveCount(0)
    return
  }
  const hint = settings.getByText('四つそろったら', { exact: false })
  await expect(hint).toBeHidden()
  await margin.click()
  await expect(hint).toBeVisible()
  await expect(page.getByRole('tab', { name: 'Terminal Lab' })).toHaveCount(0)
  await margin.click()
  await expect(hint).toBeHidden()
  await settings.getByRole('button', { name: '一般', exact: true }).click()
  await settings.getByLabel('言語', { exact: true }).selectOption('en')
  await settings.getByRole('button', { name: '保存', exact: true }).click()
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  const english = page.getByRole('dialog', { name: 'Settings' })
  await english.getByRole('button', { name: 'How to Use', exact: true }).click()
  const englishHint = english.getByText('Bring all four together', { exact: false })
  await expect(englishHint).toBeHidden()
  await english.getByText('A note in the margin', { exact: true }).click()
  await expect(englishHint).toBeVisible()
  await expect(english.getByText('四つそろったら', { exact: false })).toHaveCount(0)
  await expect(page.getByRole('tab', { name: 'Terminal Lab' })).toHaveCount(0)
})

test('secret Terminal Lab runs five simulated panes without creating a shell', async ({ egomemo: { page } }) => {
  test.skip(process.platform !== 'darwin', 'Terminal Lab has a Mac-only shortcut')
  const lab = page.getByRole('tabpanel', { name: 'Terminal Lab' })
  const previous = page.getByRole('tab', { selected: true })
  const previousName = await previous.textContent()
  await page.keyboard.press('Meta+Alt+Shift+J')
  await expect(lab).toHaveCount(0)
  await page.keyboard.press('Control+Meta+Alt+Shift+J')
  await expect(lab.getByRole('textbox')).toHaveCount(5)
  const input = lab.getByRole('textbox', { name: 'Terminal 2 input' })
  await input.press('Enter')
  await expect(lab.getByRole('progressbar')).toHaveCount(0)
  await input.fill('DEFINITELY NOT A COMMAND ; exit 255')
  await input.press('Enter')
  await input.press('Enter')
  await expect(input).toHaveValue('DEFINITELY NOT A COMMAND ; exit 255\n\n')
  await expect(lab.getByRole('progressbar')).toHaveCount(0)
  await input.press('Control+Enter')
  const controller = lab.getByRole('region', { name: 'Terminal 2', exact: true })
  await expect(controller.getByRole('progressbar')).toHaveCount(4)
  const packageLane = controller.getByTestId('terminal-show-package').first()
  const firstPackage = await packageLane.getAttribute('data-package')
  await expect(packageLane).not.toHaveAttribute('data-package', firstPackage!)
  const mainWidth = (await controller.boundingBox())!.width
  expect((await controller.getByRole('progressbar').first().locator('.terminal-show-track').boundingBox())!.width)
    .toBeGreaterThan(mainWidth * .65)
  await expect(lab.locator('.terminal-show-output:not(.terminal-show-coordinator)')).toHaveCount(4)
  await expect(lab.locator('.terminal-show-output').first()).not.toHaveText('')
  await expect(shell(page)).toHaveCount(0)
  await expect(controller.getByTestId('terminal-show-coordinator')).toContainText('[DEPS]')
  await expect(controller.getByTestId('terminal-show-coordinator')).toContainText('[BUILD]')
  await expect(controller.getByTestId('terminal-show-coordinator')).toContainText('[HASH]')
  await expect(controller.getByTestId('terminal-show-coordinator')).toContainText('[TEST]')
  await expect(controller.getByRole('img', { name: 'SUCCESS' })).toBeVisible({ timeout: 17_000 })
  await expect(controller.getByText('特に何もしていません。', { exact: false })).toBeVisible()
  for (const bar of await controller.getByRole('progressbar').all()) await expect(bar).toHaveAttribute('aria-valuenow', '100')
  await page.keyboard.press('Meta+w')
  await expect(lab).toHaveCount(0)
  await expect(previous).toHaveText(previousName!)
})

test.describe('app language', () => {
  test.use({ library: 'fresh', editorMode: 'rich' })

  test('switches immediately, persists on launch, and preserves existing notes', async ({ egomemo }) => {
    const { app, page, profile, root, launch } = egomemo
    const openSettings = (page: Page) => page.getByRole('button', { name: 'Settings', exact: true }).click()
    const file = join(root, welcomeFile)
    const before = await readFile(file, 'utf8')
    await expect(page.locator('html')).toHaveAttribute('lang', 'ja')
    await openSettings(page)
    let settings = page.getByRole('dialog')
    await expect(settings.getByLabel('言語', { exact: true })).toHaveValue('ja')
    await settings.getByLabel('言語', { exact: true }).selectOption('en')
    await settings.getByRole('button', { name: 'キャンセル', exact: true }).click()
    await expect(page.locator('html')).toHaveAttribute('lang', 'ja')
    await openSettings(page)
    await settings.getByLabel('言語', { exact: true }).selectOption('en')
    await settings.getByRole('button', { name: '保存', exact: true }).click()
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    await expect(active(page).getByRole('textbox', { name: 'Rich text editor' })).toBeVisible()
    await openSettings(page)
    await expect(settings.getByLabel('Language', { exact: true })).toHaveValue('en')
    await settings.getByRole('button', { name: 'How to Use', exact: true }).click()
    await expect(settings.getByRole('heading', { name: 'Write a note', exact: true })).toBeVisible()
    await settings.getByRole('button', { name: 'Close', exact: true }).last().click()
    expect(JSON.parse(await readFile(join(profile, 'settings.json'), 'utf8'))).toMatchObject({ language: 'en' })
    expect(await app.evaluate(({ Menu }) => Menu.getApplicationMenu()?.items.some(item => item.label === 'Edit'))).toBe(true)
    await app.close()

    const reopened = await launch()
    await expect(reopened.page.locator('html')).toHaveAttribute('lang', 'en')
    await expect(active(reopened.page)).toHaveAttribute('aria-label', welcomeFile)
    expect(await readFile(file, 'utf8')).toBe(before)
    await openSettings(reopened.page)
    settings = reopened.page.getByRole('dialog', { name: 'Settings' })
    await settings.getByLabel('Language', { exact: true }).selectOption('ja')
    await settings.getByRole('button', { name: 'Save', exact: true }).click()
    await expect(reopened.page.locator('html')).toHaveAttribute('lang', 'ja')
    expect(await readFile(file, 'utf8')).toBe(before)
  })
})
