// A pane drag can blur the editor before dragstart. Let each editor save and
// restore its own selection rather than relying on the browser's DOM selection.
const editors = new WeakMap<Element, () => (() => void)>()

export function registerEditorFocus(element: HTMLElement, capture: () => (() => void)) {
  editors.set(element, capture)
  return () => { editors.delete(element) }
}

export function captureEditorFocus(workspace: Element | null) {
  const element = document.activeElement
  const capture = element && workspace?.contains(element) ? editors.get(element) : undefined
  if (!capture || !element) return
  const restore = capture()
  return () => {
    const active = document.activeElement
    if (element.isConnected && !element.closest('[hidden]') &&
        (active === element || active === document.body)) {
      restore()
      const id = element.closest<HTMLElement>('[data-pane-id]')?.dataset.paneId
      return id
    }
  }
}
