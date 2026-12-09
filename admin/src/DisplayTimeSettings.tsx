import { useEffect, useState, type FormEvent } from 'react'
import { offsetLabel, validDisplayOffset } from './displayTime'
import { t } from './i18n'

type Props = { csrfToken: string; onChange: (minutes: number) => void; onDraftCleared?: () => void }

export function DisplayTimeSettings({ csrfToken, onChange, onDraftCleared }: Props) {
  const [stored, setStored] = useState<number | null>(null)
  const [selected, setSelected] = useState(180)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  useEffect(() => {
    let active = true
    fetch('/api/admin/display-time').then(async response => {
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      return response.json() as Promise<{ offset_minutes: number }>
    }).then(({ offset_minutes }) => {
      if (active && validDisplayOffset(offset_minutes)) {
        setStored(offset_minutes); setSelected(offset_minutes); onChange(offset_minutes)
      }
    }).catch(() => { if (active) setError(t('displayTimeLoadFailed')) })
    return () => { active = false }
  }, [onChange])

  async function save(event: FormEvent) {
    event.preventDefault()
    if (!validDisplayOffset(selected)) return
    setBusy(true); setError('')
    try {
      const response = await fetch('/api/admin/display-time', {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify({ offset_minutes: selected }),
      })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const value = await response.json() as { offset_minutes: number }
      setStored(value.offset_minutes); onChange(value.offset_minutes); onDraftCleared?.()
    } catch { setError(t('displayTimeSaveFailed')) }
    finally { setBusy(false) }
  }

  return <section className="settings-general" aria-label={t('displayTimeTitle')}>
    <h2>{t('displayTimeTitle')}</h2>
    <p>{t('displayTimeExplanation')}</p>
    {error && <p role="alert" className="error">{error}</p>}
    {stored == null ? <p>{t('displayTimeLoading')}</p> : <form onSubmit={save}>
      <label>{t('displayTimeOffset')}
        <select value={selected} onChange={event => setSelected(Number(event.target.value))}>
          {Array.from({ length: (840 - -720) / 15 + 1 }, (_, index) => -720 + index * 15)
            .map(minutes => <option key={minutes} value={minutes}>{offsetLabel(minutes)}</option>)}
        </select>
      </label>
      <button type="submit" disabled={busy || selected === stored}>{t('saveDisplayTime')}</button>
    </form>}
  </section>
}
