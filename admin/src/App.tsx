import { useEffect, useRef, useState, type FormEvent, type MouseEvent } from 'react'
import { ContestSetup } from './ContestSetup'
import { AccessSetup } from './AccessSetup'
import { Dashboard } from './Dashboard'
import { HallActivation } from './HallActivation'
import { EventExport } from './EventExport'
import { History } from './History'
import { Teams } from './Teams'
import { DisplayTimeSettings } from './DisplayTimeSettings'
import { GoogleCredentialSettings } from './GoogleCredentialSettings'
import { SettingsOverview } from './SettingsOverview'
import { INITIAL_DISPLAY_OFFSET_MINUTES } from './displayTime'
import { BadgeCatalog } from './BadgeCatalog'
import { BadgeLinks } from './BadgeLinks'
import { BadgeOverview } from './BadgeOverview'
import { BadgeRequests } from './BadgeRequests'
import { BadgeOperations } from './BadgeOperations'
import { BadgeHistory } from './BadgeHistory'
import { t } from './i18n'
import icpcLogo from './assets/icpc_foundation.svg'

type Admin = { id: string; username: string; is_superadmin: boolean; disabled: boolean }
type Session = { admin: Admin; csrf_token: string }
type ContestSummary = { id: string; name: string; badge_sheet_id: string | null; replacement_badge_category: string | null; materials: string[] }

type SettingsSection = 'overview' | 'general' | 'installations' | 'administrators'
type AdminPage = { kind: 'chooser' | 'create' } | { kind: 'settings'; section: SettingsSection } | {
  kind: 'badges'; section: 'overview' | 'requests' | 'access' | 'operations' | 'history' | 'setup'; requestId?: string; newRequest?: boolean; connection?: boolean
} | {
  kind: 'contest'; id: string; section: 'overview' | 'teams' | 'access' | 'operations' | 'history'; teamId?: string; editing?: boolean; teamQuery?: string
}

function pageFromHash(hash: string): AdminPage {
  if (hash === '#/contests/new') return { kind: 'create' }
  if (hash === '#/settings') return { kind: 'settings', section: 'overview' }
  const settings = /^#\/settings\/(overview|general|installations|administrators)$/.exec(hash)
  if (settings) return { kind: 'settings', section: settings[1] as SettingsSection }
  if (hash === '#/badges' || hash === '#/badges/overview') return { kind: 'badges', section: 'overview' }
  if (hash === '#/badges/requests/new') return { kind: 'badges', section: 'requests', newRequest: true }
  if (hash === '#/badges/connection' || hash === '#/badges/setup/connection') return { kind: 'badges', section: 'setup', connection: true }
  const badgePage = /^#\/badges\/(requests|access|operations|history|setup)(?:\/([0-9a-fA-F-]+))?$/.exec(hash)
  if (badgePage && (!badgePage[2] || badgePage[1] === 'requests')) return { kind: 'badges', section: badgePage[1] as Extract<AdminPage, { kind: 'badges' }>['section'], requestId: badgePage[2] }
  const [path, teamQuery] = hash.split('?', 2)
  const contest = /^#\/contests\/([0-9a-fA-F-]+)\/(overview|teams|access|operations|history)(?:\/([0-9a-fA-F-]+)(?:\/(edit))?)?$/.exec(path)
  if (contest && ((!contest[3] && teamQuery === undefined) || contest[2] === 'teams')) return { kind: 'contest', teamQuery, id: contest[1], section: contest[2] as Extract<AdminPage, { kind: 'contest' }>['section'], teamId: contest[3], editing: contest[4] === 'edit' }
  return { kind: 'chooser' }
}

async function readJson<T>(response: Response): Promise<T> {
  if (!response.ok) throw new Error(`HTTP ${response.status}`)
  return response.json() as Promise<T>
}

export function App() {
  const [session, setSession] = useState<Session | null>(null)
  const [displayOffsetMinutes, setDisplayOffsetMinutes] = useState(INITIAL_DISPLAY_OFFSET_MINUTES)
  const [accounts, setAccounts] = useState<Admin[]>([])
  const [loading, setLoading] = useState(true)
  const [needsInitialSetup, setNeedsInitialSetup] = useState(false)
  const [setupCode, setSetupCode] = useState('')
  const [error, setError] = useState('')
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [passwordVisible, setPasswordVisible] = useState(false)
  const [newUsername, setNewUsername] = useState('')
  const [newPassword, setNewPassword] = useState('')
  const [addingAdministrator, setAddingAdministrator] = useState(false)
  const [resetTarget, setResetTarget] = useState('')
  const [resetPassword, setResetPassword] = useState('')
  const [contests, setContests] = useState<ContestSummary[]>([])
  const [contestsError, setContestsError] = useState('')
  const [contestsLoading, setContestsLoading] = useState(false)
  const [badgeCatalogVersion, setBadgeCatalogVersion] = useState(0)
  const [badgeSheetId, setBadgeSheetId] = useState<string | null | undefined>(undefined)
  const [badgeSheetError, setBadgeSheetError] = useState('')
  const [hash, setHash] = useState(() => window.location.hash || '#/contests')
  const hashRef = useRef(hash)
  const dirtyRef = useRef(false)

  useEffect(() => {
    function onHashChange() {
      const next = window.location.hash || '#/contests'
      if (next === hashRef.current) return
      if (dirtyRef.current && !window.confirm(t('discardUnsavedChanges'))) {
        window.location.hash = hashRef.current
        return
      }
      dirtyRef.current = false
      hashRef.current = next
      setHash(next)
    }
    function onBeforeUnload(event: BeforeUnloadEvent) {
      if (!dirtyRef.current) return
      event.preventDefault()
      event.returnValue = ''
    }
    window.addEventListener('hashchange', onHashChange)
    window.addEventListener('beforeunload', onBeforeUnload)
    return () => {
      window.removeEventListener('hashchange', onHashChange)
      window.removeEventListener('beforeunload', onBeforeUnload)
    }
  }, [])

  useEffect(() => {
    let active = true
    Promise.all([
      fetch('/api/admin/session').then(async (response) => response.ok ? readJson<Session>(response) : null),
      fetch('/api/admin/initial-setup', { cache: 'no-store' }).then(async (response) =>
        response.ok ? readJson<{ needs_setup: boolean }>(response) : { needs_setup: false })
        .catch(() => ({ needs_setup: false })),
    ])
      .then(([value, setup]) => { if (active) { setSession(value); setNeedsInitialSetup(setup.needs_setup) } })
      .catch(() => { if (active) setError(t('apiUnavailable')) })
      .finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [])

  useEffect(() => {
    if (session) { void refreshAccounts(); void refreshContests() }
  }, [session])

  useEffect(() => {
    const page = pageFromHash(hash)
    if (!session || page.kind !== 'badges' || page.section !== 'setup') return
    let active = true
    setBadgeSheetId(undefined)
    setBadgeSheetError('')
    void fetch('/api/admin/badges/overview', { cache: 'no-store' })
      .then((response) => readJson<{ sheet: { id: string } | null }>(response))
      .then((overview) => {
        if (active) setBadgeSheetId(overview.sheet?.id ?? null)
      }).catch(() => { if (active) setBadgeSheetError(t('badgeSetupLoadFailed')) })
    return () => { active = false }
  }, [session, hash])

  useEffect(() => {
    const page = pageFromHash(hash)
    if (page.kind === 'settings' && page.section === 'administrators') return
    setResetTarget(''); setResetPassword('')
    setAddingAdministrator(false); setNewUsername(''); setNewPassword('')
  }, [hash])

  async function refreshContests() {
    setContestsLoading(true)
    try { setContests(await readJson<ContestSummary[]>(await fetch('/api/admin/contests'))); setContestsError('') }
    catch { setContestsError(t('loadContestsFailed')) }
    finally { setContestsLoading(false) }
  }

  async function refreshAccounts() {
    try { setAccounts(await readJson<Admin[]>(await fetch('/api/admin/accounts'))) }
    catch { setError(t('loadAdministratorsFailed')) }
  }

  async function mutate(path: string, body?: object) {
    if (!session) return
    const response = await fetch(path, {
      method: 'POST',
      headers: { 'X-CSRF-Token': session.csrf_token, ...(body ? { 'Content-Type': 'application/json' } : {}) },
      body: body ? JSON.stringify(body) : undefined,
    })
    if (!response.ok) throw new Error(`HTTP ${response.status}`)
  }

  async function login(event: FormEvent) {
    event.preventDefault(); setError('')
    try {
      const value = await readJson<Session>(await fetch('/api/admin/login', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ username, password }),
      }))
      setPassword(''); setPasswordVisible(false); setSession(value)
    } catch { setError(t('invalidCredentials')) }
  }

  async function createFirstAdministrator(event: FormEvent) {
    event.preventDefault(); setError('')
    try {
      const setup = await fetch('/api/admin/initial-setup', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ setup_code: setupCode, username, password }),
      })
      if (!setup.ok) throw new Error('Initial setup failed')
      setNeedsInitialSetup(false); setSetupCode('')
      const value = await readJson<Session>(await fetch('/api/admin/login', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ username, password }),
      }))
      setPassword(''); setSession(value); window.location.hash = '#/settings/general'
    } catch { setError(t('initialSetupFailed')) }
  }

  async function create(event: FormEvent) {
    event.preventDefault(); setError('')
    try {
      await mutate('/api/admin/accounts', { username: newUsername, password: newPassword })
      setNewUsername(''); setNewPassword(''); setAddingAdministrator(false); dirtyRef.current = false; await refreshAccounts()
    } catch { setError(t('createAccountFailed')) }
  }

  async function changePassword(event: FormEvent) {
    event.preventDefault(); setError('')
    try {
      await mutate(`/api/admin/accounts/${resetTarget}/password`, { password: resetPassword })
      setResetPassword('')
      if (resetTarget === session?.admin.id) { setSession(null); setAccounts([]) }
      setResetTarget(''); dirtyRef.current = false
    } catch { setError(t('changePasswordFailed')) }
  }

  async function disable(account: Admin) {
    if (!window.confirm(t('disableConfirm', { name: account.username }))) return
    setError('')
    try {
      await mutate(`/api/admin/accounts/${account.id}/disable`)
      if (account.id === session?.admin.id) { setSession(null); setAccounts([]) }
      else await refreshAccounts()
    } catch { setError(t('disableFailed')) }
  }

  async function logout() {
    if (dirtyRef.current && !window.confirm(t('discardUnsavedChanges'))) return
    setError('')
    try { await mutate('/api/admin/logout'); dirtyRef.current = false; setSession(null); setAccounts([]) }
    catch { setError(t('signOutFailed')) }
  }

  if (!session) return <main className="login-shell">
    <aside className="login-brand-panel">
      <div className="login-brand-content">
        <img className="login-logo" src={icpcLogo} alt="ICPC Foundation" />
        <div className="login-stamp">{t('registrationStamp')}</div>
      </div>
      <p className="login-brand-caption">{t('registrationCaption')}</p>
    </aside>
    <section className="login-form-panel">
      {loading ? <p>{t('loadingSession')}</p> : <form className="login-form" onSubmit={needsInitialSetup ? createFirstAdministrator : login}>
        <h1>{t(needsInitialSetup ? 'initialSetupHeading' : 'signInHeading')}</h1>
        {needsInitialSetup && <p>{t('initialSetupHint')}</p>}
        {error && <p role="alert" className="error">{error}</p>}
        {needsInitialSetup && <label>{t('initialSetupCode')}<input type="password" value={setupCode} onChange={(event) => setSetupCode(event.target.value)} autoComplete="off" required /></label>}
        <label>{t('username')}<input value={username} onChange={(event) => setUsername(event.target.value)} autoComplete="username" required /></label>
        <label>{t('password')}
          <span className="password-field">
            <input type={passwordVisible ? 'text' : 'password'} value={password} onChange={(event) => setPassword(event.target.value)} autoComplete={needsInitialSetup ? 'new-password' : 'current-password'} minLength={needsInitialSetup ? 12 : undefined} required />
            <button type="button" className="password-visibility" aria-label={t(passwordVisible ? 'hidePassword' : 'showPassword')} aria-pressed={passwordVisible} onClick={() => setPasswordVisible((visible) => !visible)}>
              {passwordVisible ? <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M3 3l18 18"/><path d="M10.6 5.1A10.7 10.7 0 0 1 12 5c5.1 0 8.6 4.3 9.5 7-.3 1-1 2.2-2 3.3M6.5 6.5C4.5 7.8 3.1 9.9 2.5 12c.9 2.7 4.4 7 9.5 7 1.3 0 2.5-.3 3.6-.8"/><path d="M9.9 9.9a3 3 0 0 0 4.2 4.2"/></svg>
                : <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M2.5 12S6 5 12 5s9.5 7 9.5 7S18 19 12 19s-9.5-7-9.5-7Z"/><circle cx="12" cy="12" r="3"/></svg>}
            </button>
          </span>
        </label>
        <button className="login-submit" type="submit">{t(needsInitialSetup ? 'createFirstAdministrator' : 'signIn')}</button>
      </form>}
    </section>
  </main>

  const page = pageFromHash(hash)
  const activeContest = page.kind === 'contest' ? contests.find((contest) => contest.id === page.id) : null

  function onNavigationClick(event: MouseEvent<HTMLElement>) {
    const target = event.target
    if (!(target instanceof Element) || !target.closest('a[href^="#/"]') || !dirtyRef.current) return
    if (!window.confirm(t('discardUnsavedChanges'))) { event.preventDefault(); return }
    dirtyRef.current = false
  }

  return <main className="admin-shell" onChangeCapture={(event) => {
    const target = event.target
    if (target instanceof Element && (target.closest('form') || target.hasAttribute('data-draft'))) dirtyRef.current = true
  }} onClickCapture={onNavigationClick}>
    <header className="admin-topbar"><h1 className="admin-brand"><a href="#/contests">{t('adminTitle')}</a></h1>
      <nav className="admin-global-nav" aria-label={t('globalNavigation')}>
        <a href="#/contests" aria-current={page.kind === 'chooser' || page.kind === 'create' || page.kind === 'contest' ? 'page' : undefined}>{t('contestsTitle')}</a>
        <a href="#/badges" aria-current={page.kind === 'badges' ? 'page' : undefined}>{t('badgesNavigation')}</a>
        <a href="#/settings" aria-current={page.kind === 'settings' ? 'page' : undefined}>{t('settingsNavigation')}</a>
      </nav>
      <div className="admin-identity"><span>{t('accountLabel', { name: session.admin.username })}</span><button type="button" onClick={logout}>{t('signOut')}</button></div>
    </header>
    {error && <p role="alert" className="error">{error}</p>}
    <>
      {page.kind === 'chooser' && <section className="admin-page">
        <div className="admin-page-heading"><h1>{t('chooseContestTitle')}</h1><a className="action-link" href="#/contests/new">{t('createContestTitle')}</a></div>
        {contestsError && <p role="alert" className="error">{contestsError}</p>}
        {contestsLoading && <p>{t('loadingContests')}</p>}
        <div className="contest-cards">{contests.map((contest) => <a className="contest-card" key={contest.id} href={`#/contests/${encodeURIComponent(contest.id)}/overview`}>
          <strong>{contest.name}</strong><span className="card-arrow" aria-hidden="true">→</span>
        </a>)}</div>
        {!contestsLoading && !contestsError && contests.length === 0 && <p>{t('noContestsYet')}</p>}
      </section>}
      {page.kind === 'create' && <section className="admin-page"><a href="#/contests">← {t('chooseContestTitle')}</a>
        <ContestSetup csrfToken={session.csrf_token} scope="create" onCreated={(id) => {
          dirtyRef.current = false
          void refreshContests().then(() => { window.location.hash = `#/contests/${encodeURIComponent(id)}/overview` })
        }} />
      </section>}
      {page.kind === 'contest' && <section className="admin-page">
        {activeContest ? <>
          <div className="admin-page-heading"><h1>{activeContest.name}</h1><a href="#/contests">{t('switchContest')}</a></div>
          <nav className="admin-section-nav" aria-label={t('contestNavigation')}>
            {(['overview', 'teams', 'access', 'operations', 'history'] as const).map((section) => <a key={section} href={`#/contests/${encodeURIComponent(page.id)}/${section}`} aria-current={page.section === section ? 'page' : undefined}>
              {t(({ overview: 'overviewTitle', teams: 'teamsTitle', access: 'accessTitle', operations: 'operationsTitle', history: 'historyTitle' } as const)[section])}
            </a>)}
          </nav>
          {page.section === 'overview' && <>
            <Dashboard key={page.id} csrfToken={session.csrf_token} displayOffsetMinutes={displayOffsetMinutes} view="overview" contestId={page.id} materials={activeContest.materials ?? []} />
            <HallActivation key={`hall-admission:${page.id}`} contestId={page.id} contestName={activeContest.name} csrfToken={session.csrf_token} />
            <EventExport key={`event-export:${page.id}`} contestId={page.id} csrfToken={session.csrf_token} onDraftCleared={() => { dirtyRef.current = false }} />
          </>}
          {page.section === 'teams' && <Teams key={page.id} contestId={page.id} teamQuery={page.teamQuery} selectedTeamId={page.teamId} editing={page.editing}
            displayOffsetMinutes={displayOffsetMinutes} csrfToken={session.csrf_token} onDraftCleared={() => { dirtyRef.current = false }} />}
          {page.section === 'access' && <AccessSetup key={page.id} csrfToken={session.csrf_token} scope="contest" contestId={page.id} onDraftCleared={() => { dirtyRef.current = false }} />}
          {page.section === 'operations' && <Dashboard csrfToken={session.csrf_token} displayOffsetMinutes={displayOffsetMinutes} view="operations" contestId={page.id} />}
          {page.section === 'history' && <History key={page.id} contestId={page.id} displayOffsetMinutes={displayOffsetMinutes} />}
        </> : <><h1>{t('contestNotFound')}</h1><a href="#/contests">{t('chooseContestTitle')}</a></>}
      </section>}
      {page.kind === 'badges' && <section className="admin-page">
        <div className="admin-page-heading"><h1>{t('badgesSetupTitle')}</h1></div>
        <nav className="admin-section-nav" aria-label={t('badgeNavigation')}>
          {(['overview', 'requests', 'access', 'operations', 'history', 'setup'] as const).map((section) => <a key={section} href={`#/badges/${section}`} aria-current={page.section === section ? 'page' : undefined}>
            {t(({ overview: 'overviewTitle', requests: 'badgeRequestsTitle', access: 'accessTitle', operations: 'operationsTitle', history: 'historyTitle', setup: 'badgeSetupTitle' } as const)[section])}
          </a>)}
        </nav>
        {page.section === 'overview' && <BadgeOverview displayOffsetMinutes={displayOffsetMinutes} />}
        {page.section === 'requests' && <BadgeRequests selectedId={page.requestId} newRequest={page.newRequest}
          csrfToken={session.csrf_token} displayOffsetMinutes={displayOffsetMinutes} onDraftCleared={() => { dirtyRef.current = false }} />}
        {page.section === 'access' && <AccessSetup csrfToken={session.csrf_token} scope="badges" onDraftCleared={() => { dirtyRef.current = false }} />}
        {page.section === 'operations' && <BadgeOperations displayOffsetMinutes={displayOffsetMinutes} />}
        {page.section === 'history' && <BadgeHistory displayOffsetMinutes={displayOffsetMinutes} />}
        {page.section === 'setup' && (badgeSheetError ? <p role="alert" className="error">{badgeSheetError}</p>
          : badgeSheetId === undefined ? <p>{t('loadingDashboard')}</p>
          : page.connection && badgeSheetId === null ? <>
          <a className="badge-setup-back" href="#/badges/setup">← {t('badgeSetupTitle')}</a>
          <ContestSetup csrfToken={session.csrf_token} scope="badges" onUpdated={() => { dirtyRef.current = false; void refreshContests(); setBadgeSheetId(undefined); window.location.hash = '#/badges/setup' }} />
        </> : <div className="badge-setup">
          {badgeSheetId === null && <div className="badge-setup-connection"><h2>{t('badgesConnectionTitle')}</h2>
            <a className="action-link" href="#/badges/setup/connection">{t('badgeConnectSheet')}</a></div>}
          <BadgeCatalog key={`catalog:${badgeSheetId}`} sheetId={badgeSheetId} csrfToken={session.csrf_token} onChanged={() => { dirtyRef.current = false; setBadgeCatalogVersion((value) => value + 1) }} />
          <BadgeLinks key={`links:${badgeSheetId}`} sheetId={badgeSheetId} catalogVersion={badgeCatalogVersion} csrfToken={session.csrf_token} onChanged={() => { dirtyRef.current = false; void refreshContests() }} />
        </div>)}
      </section>}
      {page.kind === 'settings' && <section className="admin-page">
        <div className="admin-page-heading"><h1>{t('installationSettingsTitle')}</h1></div>
        <nav className="admin-section-nav" aria-label={t('settingsNavigation')}>
          {(['overview', 'general', 'installations', 'administrators'] as const).map(section => <a key={section} href={`#/settings/${section}`} aria-current={page.section === section ? 'page' : undefined}>
            {t(({ overview: 'overviewTitle', general: 'settingsGeneral', installations: 'settingsInstallations', administrators: 'administrators' } as const)[section])}
          </a>)}
        </nav>
        {page.section === 'overview' && <SettingsOverview displayOffsetMinutes={displayOffsetMinutes} />}
        {page.section === 'general' && <><GoogleCredentialSettings csrfToken={session.csrf_token} isSuperadmin={session.admin.is_superadmin} />
          <DisplayTimeSettings csrfToken={session.csrf_token} onChange={setDisplayOffsetMinutes} onDraftCleared={() => { dirtyRef.current = false }} /></>}
        {page.section === 'installations' && <AccessSetup csrfToken={session.csrf_token} scope="installation" displayOffsetMinutes={displayOffsetMinutes} />}
        {page.section === 'administrators' && <div className="settings-administrators">
          <div className="settings-administrators-heading"><h2>{t('administrators')}</h2><button type="button" onClick={() => { setResetTarget(''); setNewUsername(''); setNewPassword(''); setAddingAdministrator(true) }}>{t('addAdministrator')}</button></div>
          <div className="settings-summary-list">{accounts.map((account) => <div className="settings-account-row" key={account.id}>
            <div><strong>{account.username}</strong><span>{account.is_superadmin ? t('settingsProtectedAccount') : account.disabled ? t('settingsDisabledAccount') : t('settingsActiveAccount')}</span></div>
            <div className="settings-account-actions">
              {!account.disabled && (!account.is_superadmin || account.id === session.admin.id) && <button type="button" onClick={() => { setAddingAdministrator(false); setResetTarget(account.id) }}>{t('changePassword')}</button>}
              {!account.is_superadmin && !account.disabled && <button type="button" onClick={() => disable(account)}>{t('disable')}</button>}
            </div>
          </div>)}</div>
          {resetTarget && <form className="settings-account-form" onSubmit={changePassword}>
            <h3>{t('changePasswordFor', { name: accounts.find((account) => account.id === resetTarget)?.username ?? '' })}</h3>
            <label>{t('newPassword')}<input type="password" minLength={12} maxLength={1024} value={resetPassword} onChange={(event) => setResetPassword(event.target.value)} autoComplete="new-password" required /></label>
            <div><button type="submit">{t('savePassword')}</button><button type="button" onClick={() => { setResetTarget(''); setResetPassword(''); dirtyRef.current = false }}>{t('cancel')}</button></div>
          </form>}
          {addingAdministrator && <form className="settings-account-form" onSubmit={create}>
            <h3>{t('addAdministrator')}</h3>
            <label>{t('username')}<input value={newUsername} onChange={(event) => setNewUsername(event.target.value)} required /></label>
            <label>{t('initialPassword')}<input type="password" minLength={12} maxLength={1024} value={newPassword} onChange={(event) => setNewPassword(event.target.value)} autoComplete="new-password" required /></label>
            <div><button type="submit">{t('createAccount')}</button><button type="button" onClick={() => { setAddingAdministrator(false); setNewUsername(''); setNewPassword(''); dirtyRef.current = false }}>{t('cancel')}</button></div>
          </form>}
        </div>}
      </section>}
    </>
  </main>
}
