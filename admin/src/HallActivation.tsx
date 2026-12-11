import { useEffect, useState } from 'react'
import { t } from './i18n'

async function readStatus(response: Response): Promise<boolean> {
  if (!response.ok) throw new Error(`HTTP ${response.status}`)
  const value = await response.json() as { hall_admission_enabled: boolean }
  if (typeof value.hall_admission_enabled !== 'boolean') throw new Error('Invalid hall admission status')
  return value.hall_admission_enabled
}

export function HallActivation({ contestId, contestName, csrfToken }: {
  contestId: string; contestName: string; csrfToken: string
}) {
  const path = `/api/admin/contests/${contestId}/hall-admission`
  const [enabled, setEnabled] = useState<boolean | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  useEffect(() => {
    let active = true
    void fetch(path, { cache: 'no-store' }).then(readStatus)
      .then((status) => { if (active) setEnabled(status) })
      .catch(() => { if (active) setError(t('hallAdmissionLoadFailed')) })
    return () => { active = false }
  }, [path])

  async function activate() {
    if (busy || enabled !== false) return
    if (!window.confirm(t('hallAdmissionConfirm', { contest: contestName }))) return
    setBusy(true)
    setError('')
    try {
      const response = await fetch(`${path}/activate`, {
        method: 'POST',
        headers: { 'X-CSRF-Token': csrfToken },
      })
      setEnabled(await readStatus(response))
    } catch { setError(t('hallAdmissionActivateFailed')) }
    finally { setBusy(false) }
  }

  return <section className="settings-general" aria-label={t('hallAdmissionTitle')}>
    <h2>{t('hallAdmissionTitle')}</h2>
    {error && <p role="alert" className="error">{error}</p>}
    {enabled == null ? !error && <p role="status">{t('hallAdmissionLoading')}</p> : <>
      <p role="status">{enabled ? t('hallAdmissionEnabled') : t('hallAdmissionOff')}</p>
      {!enabled && <button type="button" onClick={() => void activate()} disabled={busy}>
        {busy ? t('hallAdmissionActivating') : t('hallAdmissionActivate')}
      </button>}
    </>}
  </section>
}
