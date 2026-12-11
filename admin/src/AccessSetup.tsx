import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { displayTime } from './displayTime'
import { t } from './i18n'

type Resource = { id: string; kind: 'contest' | 'badges'; name: string; code_configured: boolean; code_value?: string | null }
type AccessRequest = { id: string; kind: Resource['kind']; installation_id: string; display_name: string; resource_id: string; resource_name: string; state: string }
type Permission = 'registration' | 'hall_admission'
type PermissionChoice = Permission | 'both' | ''
type Grant = { permissions?: Permission[]; id: string; kind: Resource['kind']; installation_id: string; display_name: string; resource_id: string; resource_name: string; role: string }
type Overview = { resources: Resource[]; requests: AccessRequest[]; grants: Grant[] }
type Installation = { id: string; display_name: string; revoked: boolean; contest_grants: number; badge_role: string | null; last_seen_at_ms: number }

function grantedChoice(grant: Grant): PermissionChoice {
  const rights = grant.permissions ?? ['registration']
  if (rights.includes('registration')) return rights.includes('hall_admission') ? 'both' : 'registration'
  return rights.includes('hall_admission') ? 'hall_admission' : ''
}

function permissions(choice: PermissionChoice): Permission[] {
  return choice === 'both' ? ['registration', 'hall_admission'] : choice ? [choice] : []
}

function PermissionSelector({ value, onChange }: { value: PermissionChoice; onChange: (value: PermissionChoice) => void }) {
  return <select data-draft aria-label={t('contestPermissions')} value={value} onChange={(event) => onChange(event.target.value as PermissionChoice)}>
    <option value="" disabled>{t('selectContestPermissions')}</option>
    <option value="registration">{t('permissionRegistration')}</option>
    <option value="hall_admission">{t('permissionHallAdmission')}</option>
    <option value="both">{t('permissionBoth')}</option>
  </select>
}

function badgeRoleLabel(role: string) {
  return role === 'printer' ? t('badgePrinter') : t('badgeRegistrar')
}

export function AccessSetup({ csrfToken, scope = 'all', contestId, onDraftCleared, displayOffsetMinutes = 180 }: {
  csrfToken: string; scope?: 'all' | 'contest' | 'badges' | 'installation'; contestId?: string; onDraftCleared?: () => void; displayOffsetMinutes?: number
}) {
  const [overview, setOverview] = useState<Overview>({ resources: [], requests: [], grants: [] })
  const [installations, setInstallations] = useState<Installation[]>([])
  const [installationsLoaded, setInstallationsLoaded] = useState(false)
  const [resourceId, setResourceId] = useState('')
  const [code, setCode] = useState('')
  const [changingCode, setChangingCode] = useState(false)
  const [badgeRoles, setBadgeRoles] = useState<Record<string, 'registrar' | 'printer'>>({})
  const [choices, setChoices] = useState<Record<string, PermissionChoice>>({})
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')

  const refresh = useCallback(async () => {
    if (scope === 'installation') {
      const dashboard = await fetch('/api/admin/dashboard?global_only=true', { cache: 'no-store' })
      if (!dashboard.ok) throw new Error(`HTTP ${dashboard.status}`)
      const data = await dashboard.json() as { registrars: Installation[] }
      setInstallations(data.registrars)
      setInstallationsLoaded(true)
      return
    }
    const response = await fetch('/api/admin/access', { cache: 'no-store' })
    if (!response.ok) throw new Error(`HTTP ${response.status}`)
    setOverview(await response.json() as Overview)
  }, [scope])

  useEffect(() => { void refresh().catch(() => setError(t('accessLoadFailed'))) }, [refresh])

  async function post(path: string, body?: object) {
    const response = await fetch(path, {
      method: 'POST',
      headers: { 'X-CSRF-Token': csrfToken, ...(body ? { 'Content-Type': 'application/json' } : {}) },
      body: body ? JSON.stringify(body) : undefined,
    })
    if (!response.ok) throw new Error(`HTTP ${response.status}`)
  }

  async function saveCode(event: FormEvent) {
    event.preventDefault()
    const resource = scope === 'contest'
      ? overview.resources.find((item) => item.kind === 'contest' && item.id === contestId)
      : scope === 'badges' ? overview.resources.find((item) => item.kind === 'badges')
        : overview.resources.find((item) => item.id === resourceId)
    if (!resource) return
    setError(''); setMessage('')
    try {
      await post('/api/admin/access/code', { kind: resource.kind, resource_id: resource.id, code })
      setCode('')
      setChangingCode(false)
      onDraftCleared?.()
      setMessage(t('accessCodeSaved'))
      await refresh()
    } catch { setError(t('accessCodeFailed')) }
  }

  async function decide(request: AccessRequest, decision: 'approved' | 'rejected') {
    setError(''); setMessage('')
    try {
      await post(`/api/admin/access/requests/${request.id}/decision`, {
        kind: request.kind, decision,
        ...(request.kind === 'contest' && decision === 'approved' ? { permissions: permissions(choices[request.id]) } : {}),
        ...(request.kind === 'badges' && decision === 'approved' ? { role: badgeRoles[request.id] ?? 'registrar' } : {}),
      })
      await refresh()
      onDraftCleared?.()
    } catch { setError(t('accessDecisionFailed')) }
  }

  async function changeGrant(grant: Grant, action: 'revoke' | 'promote_printer' | 'demote_registrar' | 'set_permissions') {
    if (action === 'revoke' && !window.confirm(t('accessRevokeConfirm', { name: grant.display_name, resource: grant.resource_name }))) return
    setError(''); setMessage('')
    try {
      await post(`/api/admin/access/grants/${grant.id}/action`, {
        kind: grant.kind, action,
        ...(action === 'set_permissions' ? { permissions: permissions(choices[grant.id]) } : {}),
      })
      if (action === 'set_permissions') {
        setChoices((current) => {
          const next = { ...current }
          delete next[grant.id]
          return next
        })
        onDraftCleared?.()
      }
      await refresh()
    } catch { setError(t('accessGrantFailed')) }
  }

  async function revokeInstallation(grant: { installation_id: string; display_name: string }) {
    if (!window.confirm(t('accessRevokeInstallationConfirm', { name: grant.display_name }))) return
    setError(''); setMessage('')
    try {
      await post(`/api/admin/access/installations/${grant.installation_id}/revoke`)
      await refresh()
    } catch { setError(t('accessGrantFailed')) }
  }

  const inScope = (kind: Resource['kind'], id: string) => scope === 'all'
    || (scope === 'contest' && kind === 'contest' && id === contestId)
    || (scope === 'badges' && kind === 'badges')
  const resources = overview.resources.filter((resource) => inScope(resource.kind, resource.id))
  const contestResource = scope === 'contest' ? resources[0] : undefined
  const badgeResource = scope === 'badges' ? resources[0] : undefined
  const requests = overview.requests.filter((request) => inScope(request.kind, request.resource_id) && request.state === 'pending')
  const grants = overview.grants.filter((grant) => inScope(grant.kind, grant.resource_id))
  return <section className={scope === 'installation' ? 'settings-installations' : 'contest-setup access-setup'} aria-label={scope === 'installation' ? t('settingsInstallations') : scope === 'all' ? t('installationAccess') : t('accessTitle')}>
    {scope === 'all' && <h2>{t('installationAccess')}</h2>}
    {error && <p role="alert" className="error">{error}</p>}
    {message && <p role="status">{message}</p>}
    {scope === 'installation' ? <>
      <div className="settings-installations-toolbar"><p>{t('settingsInstallationHint')}</p><button type="button" onClick={() => void refresh().then(() => setError('')).catch(() => setError(t('accessLoadFailed')))}>{t('overviewRefresh')}</button></div>
      {!installationsLoaded && !error && <p>{t('loadingInstallations')}</p>}
      {installationsLoaded && installations.length === 0 && <p>{t('noInstallations')}</p>}
      <div className="settings-summary-list">{installations.map((installation) => <div className="settings-installation-row" key={installation.id}>
        <div><strong>{installation.display_name}</strong><span>{installation.revoked ? t('revoked') : t('active')}</span></div>
        <div className="settings-installation-details">
          <span>{t('settingsContestGrants', { count: installation.contest_grants })}</span>
          <span>{t('settingsBadgeRole', { role: installation.badge_role ? badgeRoleLabel(installation.badge_role) : t('settingsNoBadgeRole') })}</span>
          <span>{t('settingsLastSeen', { time: displayTime(installation.last_seen_at_ms, displayOffsetMinutes) })}</span>
        </div>
        {!installation.revoked && <button type="button" onClick={() => void revokeInstallation({ installation_id: installation.id, display_name: installation.display_name })}>{t('revokeInstallation')}</button>}
      </div>)}</div>
    </> : <>
    {(scope === 'contest' || scope === 'badges') && <div className="access-code-row">
      <div><h3>{t('invitationCode')}</h3><p className="access-code-value">{(scope === 'contest' ? contestResource : badgeResource)?.code_value
        ? <code>{(scope === 'contest' ? contestResource : badgeResource)?.code_value}</code>
        : !(scope === 'contest' ? contestResource : badgeResource) ? t('loadingAccess')
          : (scope === 'contest' ? contestResource : badgeResource)?.code_configured ? t('existingCodeUnavailable') : t('codeNotSet')}</p></div>
      {(scope === 'contest' ? contestResource : badgeResource) && !changingCode && <button type="button" onClick={() => setChangingCode(true)}>{(scope === 'contest' ? contestResource : badgeResource)?.code_configured ? t('changeCode') : t('setCode')}</button>}
    </div>}
    {(scope === 'all' || changingCode) && <form className="access-code-form" onSubmit={saveCode}>
      {scope === 'all' && <h3>{t('invitationCodes')}</h3>}
      {scope === 'all' && <>
      <label>{t('accessResource')}<select value={resourceId} onChange={(event) => setResourceId(event.target.value)} required>
        <option value="">{t('selectResource')}</option>
        {resources.map((resource) => <option key={resource.id} value={resource.id}>{resource.name} — {resource.kind} {resource.code_configured ? `(${t('codeConfigured')})` : ''}</option>)}
      </select></label></>}
      <label>{scope === 'all' ? t('invitationCode') : t('newInvitationCode')}<input type="text" autoComplete="off" maxLength={128} value={code} onChange={(event) => setCode(event.target.value)} required /></label>
      <div className="access-code-actions"><button type="submit">{t('saveInvitationCode')}</button>
        {scope !== 'all' && <button type="button" onClick={() => { setChangingCode(false); setCode(''); onDraftCleared?.() }}>{t('cancel')}</button>}</div>
    </form>}
    <h3>{t('pendingAccessRequests')}</h3>
    {requests.length === 0 && <p>{t('noPendingRequests')}</p>}
    <ul>{requests.map((request) => <li key={request.id}>
      {request.display_name}{scope === 'all' && ` — ${request.resource_name} (${request.kind})`}
      {request.kind === 'badges' && <select data-draft aria-label={t('badgeAccessRole')} value={badgeRoles[request.id] ?? 'registrar'} onChange={(event) => setBadgeRoles({ ...badgeRoles, [request.id]: event.target.value as 'registrar' | 'printer' })}>
        <option value="registrar">{t('badgeRegistrar')}</option><option value="printer">{t('badgePrinter')}</option>
      </select>}
      {request.kind === 'contest' && <PermissionSelector value={choices[request.id] ?? ''}
        onChange={(choice) => setChoices({ ...choices, [request.id]: choice })} />}
      <button type="button" disabled={request.kind === 'contest' && !choices[request.id]} onClick={() => void decide(request, 'approved')}>{t('approve')}</button>
      <button type="button" onClick={() => void decide(request, 'rejected')}>{t('reject')}</button>
    </li>)}</ul>
    <h3>{t('activeAccessGrants')}</h3>
    <ul>{grants.map((grant) => <li key={grant.id}>
      {grant.display_name}{scope === 'badges' ? ` · ${t('badgeAccessRole')}: ${badgeRoleLabel(grant.role)}` : scope === 'all' ? ` — ${grant.resource_name}${grant.kind === 'badges' ? ` (${badgeRoleLabel(grant.role)})` : ''}` : ''}
      {grant.kind === 'contest' && <>
        <PermissionSelector value={choices[grant.id] ?? grantedChoice(grant)}
          onChange={(choice) => setChoices({ ...choices, [grant.id]: choice })} />
        <button type="button" disabled={!choices[grant.id] || choices[grant.id] === grantedChoice(grant)}
          onClick={() => void changeGrant(grant, 'set_permissions')}>{t('savePermissions')}</button>
      </>}
      {grant.kind === 'badges' && grant.role === 'registrar' && <button type="button" onClick={() => void changeGrant(grant, 'promote_printer')}>{t('promotePrinter')}</button>}
      {grant.kind === 'badges' && grant.role === 'printer' && <button type="button" onClick={() => void changeGrant(grant, 'demote_registrar')}>{t('demoteRegistrar')}</button>}
      <button type="button" onClick={() => void changeGrant(grant, 'revoke')}>{t('revokeGrant')}</button>
      {scope === 'all' && <button type="button" onClick={() => void revokeInstallation(grant)}>{t('revokeInstallation')}</button>}
    </li>)}</ul></>}
  </section>
}
