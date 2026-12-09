import { useEffect, useState, type FormEvent } from 'react'
import { t } from './i18n'

type CredentialStatus = { upload_available: boolean; configured: boolean; service_account_email: string | null }

export function GoogleCredentialSettings({ csrfToken, isSuperadmin }: { csrfToken: string; isSuperadmin: boolean }) {
  const [status, setStatus] = useState<CredentialStatus | null>(null)
  const [file, setFile] = useState<File | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')

  useEffect(() => {
    let active = true
    void fetch('/api/admin/google-credential', { cache: 'no-store' })
      .then(async (response) => {
        if (!response.ok) throw new Error('Credential status unavailable')
        return response.json() as Promise<CredentialStatus>
      })
      .then((value) => { if (active) setStatus(value) })
      .catch(() => { if (active) setError(t('googleCredentialLoadFailed')) })
    return () => { active = false }
  }, [])

  async function save(event: FormEvent) {
    event.preventDefault()
    if (!file || busy) return
    setBusy(true); setError(''); setMessage('')
    try {
      if (file.size > 64 * 1024) throw new Error(t('googleCredentialTooLarge'))
      const response = await fetch('/api/admin/google-credential', {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify({ json: await file.text() }),
      })
      if (!response.ok) throw new Error(t('googleCredentialUploadFailed'))
      setStatus(await response.json() as CredentialStatus)
      setFile(null); setMessage(t('googleCredentialSaved'))
    } catch (caught) { setError(String(caught)) }
    finally { setBusy(false) }
  }

  return <section className="settings-google" aria-label={t('googleCredentialTitle')}>
    <h2>{t('googleCredentialTitle')}</h2>
    {!status ? <p>{t('settingsChecking')}</p> : <>
      <p>{status.configured ? t('googleCredentialConfigured', { email: status.service_account_email ?? '' }) : t('googleCredentialMissing')}</p>
      {status.configured && <p>{t('googleCredentialAccessHint')}</p>}
      {isSuperadmin && status.upload_available && <form onSubmit={(event) => void save(event)}>
        <label>{t('googleCredentialFile')}<input type="file" accept=".json,application/json" required={!status.configured} onChange={(event) => setFile(event.target.files?.[0] ?? null)} /></label>
        <button type="submit" disabled={!file || busy}>{t(status.configured ? 'googleCredentialReplace' : 'googleCredentialUpload')}</button>
      </form>}
      {isSuperadmin && !status.upload_available && <p>{t('googleCredentialStorageUnavailable')}</p>}
    </>}
    {error && <p role="alert" className="error">{error}</p>}
    {message && <p role="status">{message}</p>}
  </section>
}
