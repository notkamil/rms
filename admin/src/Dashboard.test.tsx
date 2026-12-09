import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { Dashboard } from './Dashboard'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('contest overview separates registration, attention, Sheets delivery, badge link, and refresh age', async () => {
  const contest = { id: 'contest-1', name: 'Fictional contest', total_teams: 16, registered_teams: 5, registered_with_comment: 1,
    pending: 0, inflight: 0, blocked: 0, undelivered: 0, unresolved_conflicts: 0,
    last_successful_delivery_ms: 1730000000000, checkin_bound: true, checkin_spreadsheet_id: 'TEST_sheet-1',
    checkin_sheet_gid: 123, badges_bound: true, all_backend_changes_delivered: true }
  const data = { contests: [contest], queue: [], unresolved_conflicts: [], audit: [], registrars: [],
    integration: { checkin_credentials_configured: true, checkin_last_successful_delivery_ms: 1730000000000, badges_delivery_available: true } }
  const fetchMock = vi.fn().mockResolvedValueOnce({ ok: true, json: async () => data })
    .mockRejectedValueOnce(new Error('offline'))
    .mockResolvedValueOnce({ ok: true, json: async () => ({ ...data, contests: [{ ...contest, blocked: 1, undelivered: 1, unresolved_conflicts: 2, badges_bound: false,
      checkin_spreadsheet_id: null, checkin_sheet_gid: null }] }) })
  vi.stubGlobal('fetch', fetchMock)
  render(<Dashboard csrfToken="csrf" view="overview" contestId="contest-1" materials={['TRD', 'Dict']} />)
  expect(await screen.findByText('Total teams')).toBeTruthy()
  expect(screen.getByText('Registered (total)').nextElementSibling?.textContent).toBe('5')
  expect(screen.getByText('Registered without comment').nextElementSibling?.textContent).toBe('4')
  expect(screen.getByText('Registered with comment').nextElementSibling?.textContent).toBe('1')
  expect(screen.getByText('Check-in sheet').nextElementSibling?.textContent).toBe('Up to date')
  expect(screen.getByText('Badges').nextElementSibling?.textContent).toBe('Linked')
  expect(screen.getByText('Materials').nextElementSibling?.textContent).toBe('TRD, Dict')
  expect(screen.getByText('Materials').closest('.overview-configuration')).toBeTruthy()
  expect(screen.getByRole('link', { name: /Open in Google Sheets/ }).getAttribute('href'))
    .toBe('https://docs.google.com/spreadsheets/d/TEST_sheet-1/edit#gid=123')
  expect(screen.getByRole('link', { name: /Open in Google Sheets/ }).getAttribute('rel')).toBe('noopener noreferrer')
  expect(screen.getByText(/Updated: .* · Auto-update: every 15 sec/)).toBeTruthy()
  expect(screen.queryByText(/Pending:|Sending:/)).toBeNull()
  const refreshButton = screen.getByRole('button', { name: 'Refresh' })
  expect(refreshButton.compareDocumentPosition(screen.getByText('Total teams')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()

  fireEvent.click(refreshButton)
  await screen.findByRole('alert')
  expect(screen.getByText('Registered (total)').nextElementSibling?.textContent).toBe('5')
  expect(screen.getByText(/Updated: .* · Auto-update: every 15 sec/)).toBeTruthy()

  document.dispatchEvent(new Event('visibilitychange'))
  await waitFor(() => expect(screen.getByText('Badges').nextElementSibling?.textContent).toBe('Not linked'))
  expect(screen.getByText('Blocked deliveries').nextElementSibling?.textContent).toBe('1')
  expect(screen.getByText('Unresolved conflicts').nextElementSibling?.textContent).toBe('2')
  expect(screen.getByText('Check-in sheet').nextElementSibling?.textContent).toBe('Needs attention')
  expect(screen.queryByRole('link', { name: /Open in Google Sheets/ })).toBeNull()
  expect(screen.queryByRole('alert')).toBeNull()
  expect(fetchMock).toHaveBeenCalledWith('/api/admin/dashboard?contest_id=contest-1')
})

test('contest overview does not claim Sheets is current before a confirmed delivery', async () => {
  const contest = { id: 'contest-1', name: 'Fictional contest', total_teams: 16, registered_teams: 0, registered_with_comment: 0,
    pending: 0, inflight: 0, blocked: 0, undelivered: 0, unresolved_conflicts: 0,
    last_successful_delivery_ms: null, checkin_bound: false, badges_bound: false, all_backend_changes_delivered: true }
  vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => ({ contests: [contest], queue: [], unresolved_conflicts: [], audit: [], registrars: [],
    integration: { checkin_credentials_configured: false, checkin_last_successful_delivery_ms: null, badges_delivery_available: false } }) })))
  render(<Dashboard csrfToken="csrf" view="overview" contestId="contest-1" />)
  expect(await screen.findByText('Check-in sheet')).toBeTruthy()
  expect(screen.getByText('Check-in sheet').nextElementSibling?.textContent).toBe('Not connected')
  expect(screen.queryByRole('link', { name: /Open in Google Sheets/ })).toBeNull()
  expect(screen.queryByText('Up to date')).toBeNull()
  expect(screen.queryByText('Last confirmed check-in Sheets sync')).toBeNull()
})

test('contest Operations shows three scoped problem counts and one refresh reloads every list', async () => {
  const requests = { dashboard: 0, sheet: 0, registration: 0 }
  const ok = (value: unknown) => ({ ok: true, json: async () => value })
  let finishFirstRegistration!: (response: ReturnType<typeof ok>) => void
  const firstRegistration = new Promise<ReturnType<typeof ok>>((resolve) => { finishFirstRegistration = resolve })
  const fetchMock = vi.fn(async (path: string) => {
    if (path === '/api/admin/dashboard?contest_id=contest-1') {
      requests.dashboard += 1
      const blocked = requests.dashboard === 1 ? 1 : 0
      return ok({ contests: [{ id: 'contest-1', blocked, pending: blocked, inflight: 0 }], queue: blocked ? [{
        id: 'delivery-1', contest_id: 'contest-1', contest_name: 'Fictional contest', team_number: '007',
        state: 'blocked', delivered_version: 1, desired_version: 2, attempts: 2, created_at_ms: 1730000000000,
        error_summary: 'Temporary failure',
      }, {
        id: 'delivery-2', contest_id: 'contest-1', contest_name: 'Fictional contest', team_number: '008',
        state: 'pending', delivered_version: 1, desired_version: 2, attempts: 0, created_at_ms: 1730000000000,
        error_summary: null,
      }] : [], unresolved_conflicts: [], audit: [], registrars: [], integration: {} })
    }
    if (path === '/api/admin/checkin-conflicts') {
      requests.sheet += 1
      return ok(requests.sheet === 1 ? [
        { id: 'sheet-1', contest_id: 'contest-1', team_number: '007', created_at: '2026-12-09T01:00:00Z' },
        { id: 'sheet-2', contest_id: 'contest-2', team_number: '009', created_at: '2026-12-09T01:00:00Z' },
      ] : [])
    }
    if (path === '/api/admin/registration-conflicts') {
      requests.registration += 1
      return requests.registration === 1 ? firstRegistration : ok([])
    }
    throw new Error(`Unexpected request: ${path}`)
  })
  vi.stubGlobal('fetch', fetchMock)

  render(<Dashboard csrfToken="csrf" view="operations" contestId="contest-1" />)
  const summary = await screen.findByLabelText('Problems requiring attention')
  await waitFor(() => {
    expect(within(summary).getByText('Blocked deliveries').nextElementSibling?.textContent).toBe('1')
    expect(within(summary).getByText('Sheet discrepancies').nextElementSibling?.textContent).toBe('1')
  })
  expect(within(summary).getByText('Registration conflicts').nextElementSibling?.textContent).toBe('…')
  expect(screen.queryByText(/^Updated:/)).toBeNull()
  finishFirstRegistration(ok([{ id: 'registration-1', contest_id: 'contest-1', team_number: '008',
    author: { name: 'Fictional registrar' }, created_at: '2026-12-09T01:00:00Z' }]))
  await waitFor(() => {
    expect(within(summary).getByText('Registration conflicts').nextElementSibling?.textContent).toBe('1')
  })
  expect(screen.getByText(/Updated: .* · Auto-update: every 15 sec/)).toBeTruthy()
  expect(screen.getByText('Delivery to check-in sheet')).toBeTruthy()
  expect(screen.getByText('Pending: 1 · Sending: 0')).toBeTruthy()
  expect(screen.getByText('Temporary failure')).toBeTruthy()
  expect(screen.queryByRole('cell', { name: '008' })).toBeNull()
  expect(screen.queryByRole('columnheader', { name: 'Contest' })).toBeNull()
  expect(screen.queryByRole('button', { name: /Load .*conflicts|Load .*discrepancies/ })).toBeNull()

  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  await waitFor(() => {
    expect(within(summary).getByText('Blocked deliveries').nextElementSibling?.textContent).toBe('0')
    expect(within(summary).getByText('Sheet discrepancies').nextElementSibling?.textContent).toBe('0')
    expect(within(summary).getByText('Registration conflicts').nextElementSibling?.textContent).toBe('0')
  })
  expect(screen.getByText('No blocked deliveries.')).toBeTruthy()
  expect(screen.getByText('No sheet discrepancies.')).toBeTruthy()
  expect(screen.getByText('No registration conflicts.')).toBeTruthy()
  expect(requests).toEqual({ dashboard: 2, sheet: 2, registration: 2 })
})

test('shows pending delivery, author, conflict, and last successful sync distinctly', async () => {
  const base = {
    contests: [{ id: 'contest-1', name: 'Test contest', total_teams: 18, registered_teams: 4, registered_with_comment: 1,
      pending: 1, inflight: 0, blocked: 1, undelivered: 2, unresolved_conflicts: 1,
      last_successful_delivery_ms: 1730000000000, checkin_bound: true, badges_bound: true, all_backend_changes_delivered: false }],
    queue: [{ id: 'job-1', contest_id: 'contest-1', contest_name: 'Test contest', team_id: 'team-1', team_number: '007', state: 'blocked',
      desired_version: 2, delivered_version: 1, attempts: 2, error_summary: 'CHECK-IN output changed outside the backend', created_at_ms: 1730000000000 }],
    badge_queue: [{ id: 'badge-job-1', request_id: 'request-1', category: 'Staff', state: 'blocked', desired_status: 'Printed',
      desired_version: 2, delivered_version: 1, attempts: 1, error_summary: 'BADGES Status changed in Sheets; review the request', created_at_ms: 1730000000000 }],
    unresolved_conflicts: [{ id: 'conflict-1', contest_id: 'contest-1', team_number: '007', kind: 'checkin_external',
      previous_projection: null, observed_projection: { status: 'REGISTRED' }, desired_projection: { status: 'REG WITH COMM' }, created_at_ms: 1730000000000 }],
    audit: [{ id: 'audit-1', source: 'registration', action: 'registration.edit', actor_id: 'device-1', actor_name: 'Alex',
      contest_id: 'contest-1', team_number: '007', before_state: { free_comment: '' }, after_state: { free_comment: 'Note' }, created_at_ms: 1730000000000 }],
    registrars: [{ id: 'device-1', display_name: 'Alex', revoked: false, contest_grants: 1, badge_role: 'printer', last_seen_at_ms: 1730000000000 }],
    integration: { checkin_credentials_configured: true, checkin_last_successful_delivery_ms: 1730000000000,
      badges_delivery_available: true, badges_last_successful_delivery_ms: null, badges_pending: 0, badges_inflight: 0, badges_blocked: 1, badges_undelivered: 1,
      intake_queued: 2, intake_oldest_queued_age_seconds: 120, oldest_outbox_age_seconds: 375,
      sheets_pacing: { read_requests: 8, write_requests: 5, last_successful_request_at_ms: 1730000000000, last_429_at_ms: 1730000000000, retry_after_ms: 2500 } },
  }
  const fetchMock = vi.fn().mockResolvedValueOnce({ ok: true, json: async () => base })
    .mockResolvedValueOnce({ ok: true, json: async () => ({ ...base, contests: [{ ...base.contests[0], pending: 0, blocked: 0, undelivered: 0, unresolved_conflicts: 0, all_backend_changes_delivered: true }], queue: [], unresolved_conflicts: [] }) })
  vi.stubGlobal('fetch', fetchMock)
  render(<Dashboard csrfToken="test-csrf" />)
  await screen.findByText('2 check-in changes still need delivery or review')
  expect(screen.queryByText('All backend-accepted check-in changes delivered')).toBeNull()
  expect(screen.getByText(/Alex · registration.edit/)).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Load sheet discrepancies' })).toBeTruthy()
  expect(screen.getByText(/Badge delivery worker configured/)).toBeTruthy()
  expect(screen.getByText('Oldest undelivered Sheets change: 6 min')).toBeTruthy()
  expect(screen.getByText('Registration operations waiting on server: 2 · oldest: 2 min')).toBeTruthy()
  expect(screen.getByText('Badges undelivered: 1 · pending: 0 · sending: 0 · blocked: 1')).toBeTruthy()
  expect(screen.getByText(/Last successful Sheets request since server start:/)).toBeTruthy()
  expect(screen.getByText('request-1')).toBeTruthy()
  expect(screen.getByText(/Last Sheets rate limit: .* retry after 3 s/)).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Refresh dashboard' }))
  await waitFor(() => expect(screen.getByText('All backend-accepted check-in changes delivered')).toBeTruthy())
  expect(fetchMock).toHaveBeenCalledWith('/api/admin/dashboard')
})
