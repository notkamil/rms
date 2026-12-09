import { useEffect, useState, type FormEvent } from 'react'
import { t } from './i18n'

type Category = { id: string; name: string; color_hex: string; sort_order: number }
type SyncState = { pending: boolean; error: string | null }

async function read<T>(response: Response): Promise<T> {
  if (!response.ok) {
    const body = await response.json().catch(() => ({})) as { error?: string }
    throw new Error(body.error ?? `HTTP ${response.status}`)
  }
  return response.json() as Promise<T>
}

export function BadgeCatalog({ csrfToken, sheetId, onChanged }: { csrfToken: string; sheetId: string | null; onChanged?: () => void }) {
  const [categories, setCategories] = useState<Category[]>([])
  const [draft, setDraft] = useState<{ name: string; color_hex: string } | null>(null)
  const [sync, setSync] = useState<SyncState | null>(null)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')
  const [busy, setBusy] = useState(false)

  async function refresh() {
    setError('')
    try {
      setCategories(sheetId ? await read<Category[]>(await fetch(`/api/admin/badges/${sheetId}/categories`)) : [])
    } catch (caught) { setError(String(caught)) }
  }

  useEffect(() => { void refresh() }, [sheetId])
  useEffect(() => {
    if (!sheetId) return
    let active = true
    async function checkSync() {
      try {
        const result = await read<SyncState>(await fetch(`/api/admin/badges/${sheetId}/categories/sync`))
        if (active) setSync(result)
      } catch { if (active) setSync(null) }
    }
    void checkSync()
    const timer = window.setInterval(() => { void checkSync() }, 5000)
    return () => { active = false; window.clearInterval(timer) }
  }, [sheetId])

  async function save(event: FormEvent) {
    event.preventDefault()
    if (!sheetId || !draft || busy) return
    setBusy(true); setError(''); setMessage('')
    try {
      const result = await read<Category[]>(await fetch(`/api/admin/badges/${sheetId}/categories`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify([...categories, {
          id: crypto.randomUUID(), name: draft.name, color_hex: draft.color_hex,
          sort_order: Math.max(-1, ...categories.map((category) => category.sort_order)) + 1,
        }]),
      }))
      setCategories(result); setDraft(null); setSync({ pending: true, error: null })
      setMessage(t('badgeCatalogSaved')); onChanged?.()
    } catch (caught) { setError(String(caught)) }
    finally { setBusy(false) }
  }

  return <section className="badge-catalog">
    <div className="badge-section-heading"><h2>{t('badgeCatalog')}</h2>
      {sheetId && !draft && <button type="button" onClick={() => setDraft({ name: '', color_hex: '#808080' })}>{t('addCategory')}</button>}</div>
    {!sheetId ? <p>{t('badgeCatalogNeedsConnection')}</p> : <>
      <ul className="badge-category-list">{categories.map((category) => <li key={category.id}>
        <span className="badge-color-swatch" style={{ backgroundColor: category.color_hex }} aria-hidden="true" />
        <span>{category.name}</span>
      </li>)}</ul>
      {draft && <form className="badge-category-add" onSubmit={(event) => void save(event)}>
        <label>{t('badgeCategoryName')}<input value={draft.name} maxLength={80} required disabled={busy}
          onChange={(event) => setDraft({ ...draft, name: event.target.value })} /></label>
        <label>{t('badgeCategoryColor')}<input type="color" value={draft.color_hex} disabled={busy}
          onChange={(event) => setDraft({ ...draft, color_hex: event.target.value })} /></label>
        <div><button type="submit" disabled={busy}>{t('saveBadgeCatalog')}</button>
          <button type="button" disabled={busy} onClick={() => { setDraft(null); setError(''); onChanged?.() }}>{t('cancel')}</button></div>
      </form>}
      {sync?.pending && <p role="status" className={sync.error ? 'error' : undefined}>
        {sync.error ? t('badgeCatalogSyncFailed') : t('badgeCatalogSyncPending')}
      </p>}
    </>}
    {error && <p role="alert" className="error">{error}</p>}
    {message && !sync?.pending && <p role="status">{message}</p>}
  </section>
}
