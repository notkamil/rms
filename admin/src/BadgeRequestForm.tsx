import { useEffect, useState, type FormEvent } from 'react'
import { t } from './i18n'

type Category = { id: string; name: string; color_hex: string }
type Draft = { category_id: string; number: string; name: string; surname: string; univ: string; team: string }
type Payload = { id: string; category_id: string; number: string | null; name: string | null; surname: string | null; univ: string | null; team: string | null }

const empty: Draft = { category_id: '', number: '', name: '', surname: '', univ: '', team: '' }
const optional = (value: string) => value.trim() || null

export function BadgeRequestForm({ csrfToken, onDraftCleared }: { csrfToken: string; onDraftCleared: () => void }) {
  const [categories, setCategories] = useState<Category[]>([])
  const [sheetAvailable, setSheetAvailable] = useState<boolean | null>(null)
  const [draft, setDraft] = useState<Draft>(empty)
  const [pending, setPending] = useState<Payload | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  useEffect(() => {
    let active = true
    async function load() {
      try {
        const overviewResponse = await fetch('/api/admin/badges/overview', { cache: 'no-store' })
        if (!overviewResponse.ok) throw new Error()
        const overview = await overviewResponse.json() as { sheet: { id: string } | null }
        if (!overview.sheet) { if (active) setSheetAvailable(false); return }
        const response = await fetch(`/api/admin/badges/${overview.sheet.id}/categories`, { cache: 'no-store' })
        if (!response.ok) throw new Error()
        const result = await response.json() as Category[]
        if (active) { setCategories(result); setSheetAvailable(true) }
      } catch { if (active) setError(t('badgeNewLoadFailed')) }
    }
    void load()
    return () => { active = false }
  }, [])

  function update(field: keyof Draft, value: string) {
    setDraft((current) => ({ ...current, [field]: value }))
    setError('')
  }

  async function save(event: FormEvent) {
    event.preventDefault()
    if (busy || !csrfToken) return
    if (!pending && (!draft.category_id || (!draft.name.trim() && !draft.surname.trim()))) {
      setError(t('badgeNameRequired'))
      return
    }
    const payload = pending ?? {
      id: crypto.randomUUID(), category_id: draft.category_id,
      number: optional(draft.number), name: optional(draft.name), surname: optional(draft.surname),
      univ: optional(draft.univ), team: optional(draft.team),
    }
    setPending(payload); setBusy(true); setError('')
    try {
      const response = await fetch('/api/admin/badges/requests', {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify(payload),
      })
      if (!response.ok) {
        if (response.status < 500) setPending(null)
        throw new Error(`HTTP ${response.status}`)
      }
      const result = await response.json() as { id: string }
      setPending(null)
      onDraftCleared()
      window.location.hash = `#/badges/requests/${encodeURIComponent(result.id)}`
    } catch (caught) { setError(`${t('badgeCreateFailed')} ${String(caught)}`) }
    finally { setBusy(false) }
  }

  const chosen = categories.find((category) => category.id === draft.category_id)
  const locked = busy || !!pending
  return <section className="badge-request-form">
    <a href="#/badges/requests">← {t('badgeRequestsTitle')}</a>
    <h2>{t('badgeNewRequest')}</h2>
    {sheetAvailable === null && !error && <p>{t('loadingDashboard')}</p>}
    {sheetAvailable === false && <p>{t('badgeCatalogNeedsConnection')}</p>}
    {error && <p role="alert" className="error">{error}</p>}
    {sheetAvailable && <form onSubmit={(event) => void save(event)}>
      <label>{t('badgeCategory')}
        <span className="badge-role-row"><span className="badge-color-swatch" style={{ backgroundColor: chosen?.color_hex ?? '#d6dce6' }} aria-hidden="true" />
          <select value={draft.category_id} onChange={(event) => update('category_id', event.target.value)} disabled={locked} required>
            <option value="">{t('badgeChooseCategory')}</option>
            {categories.map((category) => <option value={category.id} key={category.id}>{category.name}</option>)}
          </select></span>
      </label>
      <div className="badge-number-row"><label>{t('badgeNumber')}
        <input value={draft.number} onChange={(event) => update('number', event.target.value)} maxLength={256} disabled={locked} /></label>
        <button type="button" className="badge-star-button" aria-label={t('badgeAddStar')} onClick={() => update('number', `${draft.number}☆`)} disabled={locked || draft.number.length >= 256}>☆</button>
      </div>
      {(['name', 'surname', 'univ', 'team'] as const).map((field) => <label key={field}>{t(({ name: 'badgeNameField', surname: 'badgeSurname', univ: 'badgeUniversity', team: 'badgeTeam' } as const)[field])}
        <input value={draft[field]} onChange={(event) => update(field, event.target.value)} maxLength={256} disabled={locked} /></label>)}
      <p className="badge-form-help">{t('badgeNameRequired')}</p>
      <div className="badge-form-actions"><a href="#/badges/requests">{t('cancel')}</a>
        <button type="submit" disabled={busy || !csrfToken || categories.length === 0}>{pending ? t('badgeRetryCreate') : t('badgeCreateRequest')}</button></div>
    </form>}
  </section>
}
