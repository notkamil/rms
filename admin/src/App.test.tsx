import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { App } from './App'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); window.history.replaceState(null, '', '/') })

function withContests(fetchMock: ReturnType<typeof vi.fn>) {
  vi.stubGlobal('fetch', vi.fn((url: string, options?: RequestInit) =>
    url === '/api/admin/initial-setup'
      ? Promise.resolve({ ok: true, json: async () => ({ needs_setup: false }) })
      : url === '/api/admin/contests' || url === '/api/admin/access' || url.startsWith('/api/admin/dashboard') || url === '/api/admin/display-time'
      ? Promise.resolve({ ok: true, json: async () => url === '/api/admin/access'
        ? { resources: [], requests: [], grants: [] }
        : url === '/api/admin/display-time'
          ? { offset_minutes: 180 }
        : url.startsWith('/api/admin/dashboard')
          ? { contests: [], queue: [], unresolved_conflicts: [], audit: [], registrars: [], integration: { checkin_credentials_configured: false, checkin_last_successful_delivery_ms: null, badges_delivery_available: false } }
          : [] })
      : (fetchMock as (url: string, options?: RequestInit) => Promise<unknown>)(url, options)))
}

test('shows the branded sign-in screen and toggles password visibility', async () => {
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue({ ok: false }))
  render(<App />)
  expect(await screen.findByRole('heading', { name: 'Sign in to your account' })).toBeTruthy()
  expect(screen.getByAltText('ICPC Foundation')).toBeTruthy()
  expect(screen.getByText('РЕГИСТРАТУРА')).toBeTruthy()
  expect(screen.getByText('A service for managing on-site registration at ICPC contests')).toBeTruthy()
  const password = screen.getByLabelText('Password') as HTMLInputElement
  expect(password.type).toBe('password')
  fireEvent.click(screen.getByRole('button', { name: 'Show password' }))
  expect(password.type).toBe('text')
  fireEvent.click(screen.getByRole('button', { name: 'Hide password' }))
  expect(password.type).toBe('password')
})

test('creates the first administrator with a one-use setup code before sign-in', async () => {
  const admin = { id: 'root-id', username: 'operator', is_superadmin: true, disabled: false }
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    if (url === '/api/admin/session') return { ok: false }
    if (url === '/api/admin/initial-setup' && !options?.method) return { ok: true, json: async () => ({ needs_setup: true }) }
    if (url === '/api/admin/initial-setup' && options?.method === 'POST') return { ok: true }
    if (url === '/api/admin/login') return { ok: true, json: async () => ({ admin, csrf_token: 'csrf' }) }
    if (url === '/api/admin/accounts' || url === '/api/admin/contests') return { ok: true, json: async () => [] }
    if (url === '/api/admin/google-credential') return { ok: true, json: async () => ({ upload_available: true, configured: false, service_account_email: null }) }
    if (url === '/api/admin/display-time') return { ok: true, json: async () => ({ offset_minutes: 180 }) }
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<App />)
  expect(await screen.findByRole('heading', { name: 'Create the first administrator' })).toBeTruthy()
  fireEvent.change(screen.getByLabelText('Setup code'), { target: { value: 'one-use-code' } })
  fireEvent.change(screen.getByLabelText('Username'), { target: { value: 'operator' } })
  fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'long unique password' } })
  fireEvent.click(screen.getByRole('button', { name: 'Create administrator' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/initial-setup', expect.objectContaining({
    method: 'POST', body: JSON.stringify({ setup_code: 'one-use-code', username: 'operator', password: 'long unique password' }),
  })))
  expect(await screen.findByText('Account: operator')).toBeTruthy()
})

test('signs in and sends CSRF token when creating an administrator', async () => {
  window.history.replaceState(null, '', '/#/settings/administrators')
  const admin = { id: 'root-id', username: 'root', is_superadmin: true, disabled: false }
  const fetchMock = vi.fn()
    .mockResolvedValueOnce({ ok: false }) // no existing session
    .mockResolvedValueOnce({ ok: true, json: async () => ({ admin, csrf_token: 'csrf-value' }) })
    .mockResolvedValueOnce({ ok: true, json: async () => [admin] })
    .mockResolvedValueOnce({ ok: true })
    .mockResolvedValueOnce({ ok: true, json: async () => [admin, { id: 'alice-id', username: 'alice', is_superadmin: false, disabled: false }] })
  withContests(fetchMock)
  render(<App />)
  fireEvent.change(await screen.findByLabelText('Username'), { target: { value: 'root' } })
  fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'correct horse battery staple' } })
  fireEvent.click(screen.getByRole('button', { name: 'Sign in' }))
  await screen.findByRole('heading', { name: 'Administrators' })
  const header = document.querySelector<HTMLElement>('.admin-topbar')!
  const navigation = within(header).getByRole('navigation', { name: 'Global navigation' })
  expect(within(navigation).getAllByRole('link').map((link) => link.textContent)).toEqual(['Contests', 'Badges', 'Settings'])
  expect(within(header).getByText('Account: root')).toBeTruthy()
  await screen.findByText('root')
  fireEvent.click(screen.getByRole('button', { name: 'Add administrator' }))
  fireEvent.change(screen.getByLabelText('Username'), { target: { value: 'alice' } })
  fireEvent.change(screen.getByLabelText('Initial password'), { target: { value: 'alice long password' } })
  fireEvent.click(screen.getByRole('button', { name: 'Create account' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/accounts', expect.objectContaining({
    method: 'POST', headers: expect.objectContaining({ 'X-CSRF-Token': 'csrf-value' }),
  })))
})

test('changes an ordinary password, disables the account, and protects the root controls', async () => {
  window.history.replaceState(null, '', '/#/settings/administrators')
  const root = { id: 'root-id', username: 'root', is_superadmin: true, disabled: false }
  const alice = { id: 'alice-id', username: 'alice', is_superadmin: false, disabled: false }
  const fetchMock = vi.fn()
    .mockResolvedValueOnce({ ok: true, json: async () => ({ admin: root, csrf_token: 'csrf-value' }) })
    .mockResolvedValueOnce({ ok: true, json: async () => [root, alice] })
    .mockResolvedValueOnce({ ok: true })
    .mockResolvedValueOnce({ ok: true })
    .mockResolvedValueOnce({ ok: true, json: async () => [root, { ...alice, disabled: true }] })
  withContests(fetchMock)
  vi.stubGlobal('confirm', vi.fn().mockReturnValue(true))
  render(<App />)
  const aliceRow = (await screen.findByText('alice')).closest<HTMLElement>('.settings-account-row')!
  const rootRow = screen.getByText('root').closest<HTMLElement>('.settings-account-row')!
  expect(within(rootRow).queryByRole('button', { name: 'Disable' })).toBeNull()
  fireEvent.click(within(aliceRow).getByRole('button', { name: 'Change password' }))
  fireEvent.change(screen.getByLabelText('New password'), { target: { value: 'new alice password' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save password' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/accounts/alice-id/password', expect.objectContaining({ method: 'POST' })))
  fireEvent.click(within(aliceRow).getByRole('button', { name: 'Disable' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/accounts/alice-id/disable', expect.objectContaining({
    method: 'POST', headers: expect.objectContaining({ 'X-CSRF-Token': 'csrf-value' }),
  })))
  await within(aliceRow).findByText('Disabled')
})

test('ordinary administrators have no controls for the protected root', async () => {
  window.history.replaceState(null, '', '/#/settings/administrators')
  const root = { id: 'root-id', username: 'root', is_superadmin: true, disabled: false }
  const alice = { id: 'alice-id', username: 'alice', is_superadmin: false, disabled: false }
  withContests(vi.fn()
    .mockResolvedValueOnce({ ok: true, json: async () => ({ admin: alice, csrf_token: 'csrf-value' }) })
    .mockResolvedValueOnce({ ok: true, json: async () => [root, alice] }))
  render(<App />)
  const rootRow = (await screen.findByText('root')).closest<HTMLElement>('.settings-account-row')!
  expect(within(rootRow).queryByRole('button')).toBeNull()
})

test('Settings separates overview, general, installations, and administrators', async () => {
  window.history.replaceState(null, '', '/#/settings')
  const admin = { id: 'root-id', username: 'root', is_superadmin: true, disabled: false }
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    if (url === '/api/admin/session') return { ok: true, json: async () => ({ admin, csrf_token: 'csrf' }) }
    if (url === '/api/admin/accounts' || url === '/api/admin/contests') return { ok: true, json: async () => [] }
    if (url === '/health/ready') return { ok: true }
    if (url === '/api/admin/dashboard?global_only=true') return { ok: true, json: async () => ({ contests: [], registrars: [] }) }
    if (url === '/api/admin/badges/overview') return { ok: true, json: async () => ({ sheet: null, blocked_deliveries: 0 }) }
    if (url === '/api/admin/display-time') return { ok: true, json: async () => ({ offset_minutes: 180 }) }
    throw new Error(url)
  }))
  render(<App />)
  const navigation = await screen.findByRole('navigation', { name: 'Settings' })
  expect(within(navigation).getAllByRole('link').map(link => link.textContent)).toEqual(['Overview', 'General', 'Installations', 'Administrators'])
  await screen.findByText('Backend and database')
  fireEvent.click(within(navigation).getByRole('link', { name: 'General' }))
  await screen.findByRole('region', { name: 'Time display' })
  expect(screen.queryByText('Backend and database')).toBeNull()
  fireEvent.click(within(navigation).getByRole('link', { name: 'Installations' }))
  await screen.findByRole('region', { name: 'Installations' })
  fireEvent.click(within(navigation).getByRole('link', { name: 'Administrators' }))
  await screen.findByRole('button', { name: 'Add administrator' })
  expect(screen.queryByText('Backend and database')).toBeNull()
})

test('signs out and returns to the login form', async () => {
  const root = { id: 'root-id', username: 'root', is_superadmin: true, disabled: false }
  const fetchMock = vi.fn()
    .mockResolvedValueOnce({ ok: true, json: async () => ({ admin: root, csrf_token: 'csrf-value' }) })
    .mockResolvedValueOnce({ ok: true, json: async () => [root] })
    .mockResolvedValueOnce({ ok: true })
  withContests(fetchMock)
  render(<App />)
  fireEvent.click(await screen.findByRole('button', { name: 'Sign out' }))
  await screen.findByRole('button', { name: 'Sign in' })
  expect(fetchMock).toHaveBeenCalledWith('/api/admin/logout', expect.objectContaining({
    method: 'POST', headers: expect.objectContaining({ 'X-CSRF-Token': 'csrf-value' }),
  }))
})

test('opens a selected contest and shows only its operations', async () => {
  const first = '00000000-0000-4000-8000-000000000001'
  const second = '00000000-0000-4000-8000-000000000002'
  const contests = [
    { id: first, name: 'Fictional Contest A', badge_sheet_id: null, replacement_badge_category: null, materials: ['TRD', 'Dict'] },
    { id: second, name: 'Fictional Contest B', badge_sheet_id: 'badge-id', replacement_badge_category: 'Contestant', materials: ['Mascot'] },
  ]
  const dashboard = { contests: contests.map((contest) => ({ ...contest, total_teams: 2, registered_teams: 1,
    registered_with_comment: 0, pending: contest.id === first ? 0 : 1, inflight: 0, blocked: contest.id === first ? 1 : 0,
    undelivered: 1, unresolved_conflicts: 0,
    last_successful_delivery_ms: null, checkin_bound: true, badges_bound: !!contest.badge_sheet_id, all_backend_changes_delivered: false })),
    queue: contests.map((contest) => ({ id: contest.id, contest_id: contest.id, contest_name: contest.name,
      team_id: contest.id, team_number: contest.id === first ? '001' : '002', state: contest.id === first ? 'blocked' : 'pending', desired_version: 1,
      delivered_version: 0, attempts: 0, error_summary: null, created_at_ms: 1730000000000 })),
    audit: [], badge_queue: [], unresolved_conflicts: [], registrars: [],
    integration: { checkin_credentials_configured: false, checkin_last_successful_delivery_ms: null, badges_delivery_available: false } }
  window.history.replaceState(null, '', '/#/contests')
  vi.stubGlobal('fetch', vi.fn(async (url: string) => ({ ok: true, json: async () => {
    if (url === '/api/admin/session') return { admin: { id: 'root', username: 'root', is_superadmin: true, disabled: false }, csrf_token: 'csrf' }
    if (url === '/api/admin/accounts') return []
    if (url === '/api/admin/contests') return contests
    if (url.startsWith('/api/admin/dashboard')) return dashboard
    if (url === '/api/admin/checkin-conflicts' || url === '/api/admin/registration-conflicts') return []
    throw new Error(url)
  } })))
  render(<App />)
  await screen.findByRole('link', { name: /Fictional Contest A/ })
  expect(screen.queryByText(/Badges: Not linked/)).toBeNull()
  fireEvent.click(await screen.findByRole('link', { name: /Fictional Contest A/ }))
  await screen.findByRole('heading', { name: 'Fictional Contest A' })
  const overview = await screen.findByRole('region', { name: 'Overview' })
  await waitFor(() => expect(within(overview).getByText('Badges').nextElementSibling?.textContent).toBe('Not linked'))
  expect(within(overview).getByText('Materials').nextElementSibling?.textContent).toBe('TRD, Dict')
  expect(screen.queryByRole('link', { name: 'Check-in setup' })).toBeNull()
  expect(within(overview).getAllByText('Badges')).toHaveLength(1)
  expect(screen.queryByText(/Replacement category/)).toBeNull()
  fireEvent.click(screen.getByRole('link', { name: 'Operations' }))
  await screen.findByText('001')
  expect(screen.queryByText('002')).toBeNull()
})

test('opens a team detail from a direct contest link', async () => {
  const contestId = '00000000-0000-4000-8000-000000000001'
  const teamId = '00000000-0000-4000-8000-000000000007'
  window.history.replaceState(null, '', `/#/contests/${contestId}/teams/${teamId}`)
  vi.stubGlobal('fetch', vi.fn(async (url: string) => ({ ok: true, json: async () => {
    if (url === '/api/admin/session') return { admin: { id: 'root', username: 'root', is_superadmin: true, disabled: false }, csrf_token: 'csrf' }
    if (url === '/api/admin/accounts') return []
    if (url === '/api/admin/contests') return [{ id: contestId, name: 'Fictional Contest', badge_sheet_id: null, replacement_badge_category: null, materials: [] }]
    if (url === `/api/admin/contests/${contestId}/teams`) return { teams: [{ id: teamId, number: '007', name: 'Byte Bards', univ: 'Northbridge University', organizer_comment: '', slots: ['Irene Mercer', null, null], registration_id: null, free_comment: '', participant_changes: [], received_materials: [] }], material_types: [] }
    if (url.startsWith('/api/admin/audit?')) return { events: [], next_cursor: null }
    throw new Error(url)
  } })))
  render(<App />)
  expect(await screen.findByText('Contestant 1: Irene Mercer')).toBeTruthy()
  expect(screen.getByRole('link', { name: '← Teams' }).getAttribute('href')).toBe(`#/contests/${contestId}/teams`)
})

test('keeps unsaved contest form when navigation is cancelled', async () => {
  window.history.replaceState(null, '', '/#/contests/new')
  vi.stubGlobal('fetch', vi.fn(async (url: string) => ({ ok: true, json: async () => {
    if (url === '/api/admin/session') return { admin: { id: 'root', username: 'root', is_superadmin: true, disabled: false }, csrf_token: 'csrf' }
    if (url === '/api/admin/accounts' || url === '/api/admin/contests') return []
    throw new Error(url)
  } })))
  vi.stubGlobal('confirm', vi.fn().mockReturnValue(false))
  render(<App />)
  fireEvent.change(await screen.findByLabelText('Contest name'), { target: { value: 'Draft contest' } })
  fireEvent.click(screen.getByRole('link', { name: /Choose a contest/ }))
  expect(window.location.hash).toBe('#/contests/new')
  expect(screen.getByDisplayValue('Draft contest')).toBeTruthy()
  expect(window.confirm).toHaveBeenCalledWith('Discard unsaved changes on this page?')
})

test('opens a created badge request without asking to discard the saved form', async () => {
  const requestId = '00000000-0000-4000-8000-000000000009'
  window.history.replaceState(null, '', '/#/badges/requests/new')
  const confirm = vi.fn().mockReturnValue(false)
  vi.stubGlobal('confirm', confirm)
  vi.stubGlobal('fetch', vi.fn(async (url: string, options?: RequestInit) => {
    if (url === '/api/admin/session') return { ok: true, json: async () => ({
      admin: { id: 'root', username: 'root', is_superadmin: true, disabled: false }, csrf_token: 'csrf',
    }) }
    if (url === '/api/admin/accounts' || url === '/api/admin/contests') return { ok: true, json: async () => [] }
    if (url === '/api/admin/badges/overview') return { ok: true, json: async () => ({ sheet: { id: 'sheet-id' } }) }
    if (url === '/api/admin/badges/sheet-id/categories') return { ok: true, json: async () => [
      { id: 'category-id', name: 'Staff', color_hex: '#175433' },
    ] }
    if (url === '/api/admin/badges/requests' && options?.method === 'POST') return { ok: true, json: async () => ({ id: requestId }) }
    if (url.startsWith('/api/admin/badges/requests?')) return { ok: true, json: async () => ({ requests: [], next_cursor: null }) }
    if (url === `/api/admin/badges/requests/${requestId}`) return { ok: false, status: 404 }
    throw new Error(url)
  }))
  render(<App />)
  fireEvent.change(await screen.findByRole('combobox', { name: 'Category' }), { target: { value: 'category-id' } })
  fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'Fictional' } })
  fireEvent.click(screen.getByRole('button', { name: 'Create request' }))
  await waitFor(() => expect(window.location.hash).toBe(`#/badges/requests/${requestId}`))
  expect(confirm).not.toHaveBeenCalled()
})

test('Badges setup keeps one category catalog after cancelling a link edit', async () => {
  window.history.replaceState(null, '', '/#/badges/setup')
  const contest = { id: 'contest-id', name: 'Fictional Contest', checkin_gid: 0,
    badge_sheet_id: 'badge-id', replacement_badge_category: 'Contestant', materials: [] }
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => ({ ok: true, json: async () => {
    if (url === '/api/admin/session') return { admin: { id: 'root', username: 'root', is_superadmin: true, disabled: false }, csrf_token: 'csrf' }
    if (url === '/api/admin/accounts') return []
    if (url === '/api/admin/contests') return [contest]
    if (url === '/api/admin/badges/overview') return { sheet: { id: 'badge-id' } }
    if (url === '/api/admin/badges/badge-id/categories') return [{ id: 'category-id', name: 'Contestant', color_hex: '#B72D20', sort_order: 0 }]
    if (url === '/api/admin/badges/badge-id/categories/sync') return { pending: false, error: null }
    throw new Error(`${url} ${options?.method}`)
  } }))
  vi.stubGlobal('fetch', fetchMock)
  render(<App />)
  await screen.findByRole('button', { name: 'Edit' })
  expect(screen.getAllByRole('heading', { name: 'Badge categories and colors' })).toHaveLength(1)
  const contestReads = fetchMock.mock.calls.filter(([url]) => url === '/api/admin/contests').length
  fireEvent.click(screen.getByRole('button', { name: 'Edit' }))
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(screen.getAllByRole('heading', { name: 'Badge categories and colors' })).toHaveLength(1)
  expect(fetchMock.mock.calls.filter(([url]) => url === '/api/admin/contests')).toHaveLength(contestReads)
})

test('Badges setup remains connected after unlinking its last contest and can link it again', async () => {
  window.history.replaceState(null, '', '/#/badges/setup')
  let contest = { id: 'contest-id', name: 'Fictional Contest', checkin_gid: 0,
    badge_sheet_id: 'badge-id' as string | null, replacement_badge_category: 'Contestant' as string | null, materials: [] }
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => ({ ok: true, json: async () => {
    if (url === '/api/admin/session') return { admin: { id: 'root', username: 'root', is_superadmin: true, disabled: false }, csrf_token: 'csrf' }
    if (url === '/api/admin/accounts') return []
    if (url === '/api/admin/contests') return [contest]
    if (url === '/api/admin/badges/overview') return { sheet: { id: 'badge-id' } }
    if (url === '/api/admin/badges/badge-id/categories') return [{ id: 'category-id', name: 'Contestant', color_hex: '#B72D20', sort_order: 0 }]
    if (url === '/api/admin/badges/badge-id/categories/sync') return { pending: false, error: null }
    if (url === '/api/admin/badges/links/contest-id/remove') {
      contest = { ...contest, badge_sheet_id: null, replacement_badge_category: null }
      return contest
    }
    if (url === '/api/admin/badges/links' && options?.method === 'POST') {
      contest = { ...contest, badge_sheet_id: 'badge-id', replacement_badge_category: 'Contestant' }
      return contest
    }
    throw new Error(url)
  } }))
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('confirm', vi.fn().mockReturnValue(true))
  render(<App />)
  fireEvent.click(await screen.findByRole('button', { name: 'Unlink' }))
  expect(await screen.findByText('Fictional Contest unlinked from badges.')).toBeTruthy()
  expect(screen.getByRole('heading', { name: 'Badge categories and colors' })).toBeTruthy()
  expect(screen.queryByRole('link', { name: 'Connect spreadsheet' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Add link' }))
  fireEvent.change(screen.getByLabelText('Contest name'), { target: { value: 'contest-id' } })
  fireEvent.change(screen.getByLabelText('Automatic replacement badge category'), { target: { value: 'Contestant' } })
  fireEvent.click(screen.getByRole('button', { name: 'Link contest' }))
  expect(await screen.findByText('Fictional Contest linked to Badges.')).toBeTruthy()
  expect(fetchMock).toHaveBeenCalledWith('/api/admin/badges/links', expect.objectContaining({ method: 'POST' }))
})
