import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { Teams } from './Teams'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks(); Reflect.deleteProperty(document, 'visibilityState'); window.location.hash = '' })

const teams = [
  { id: 'team-1', number: '007', name: 'Byte Bards', univ: 'Northbridge University', organizer_comment: '',
    slots: ['Irene Mercer', 'Omar Lee', null], registration_id: 'reg-1', free_comment: 'Needs a quiet room',
    participant_changes: [{ slot_no: 1, kind: 'replacement', original_name_snapshot: 'Irene Mercer',
      absence_reason_text: null, replacement_reason_text: 'Approved', replacement_name: 'Mina', replacement_surname: 'Zhou' }],
    received_materials: ['TRD'] },
  { id: 'team-2', number: '013', name: 'Stack Pilots', univ: 'Westhaven University', organizer_comment: '',
    slots: ['Alex Vale', null, null], registration_id: null, free_comment: '', participant_changes: [], received_materials: [] },
]

function teamState(kind: string) {
  return { ok: true, json: async () => ({
    contest_id: 'contest-1', team_id: 'team-1', registration_id: 'reg-1', registration_version: 2,
    last_sequence: 1, hall_admission_enabled: false, latest_admission: null, active_disqualification: null,
    history: [{ id: 'audit-1', source: 'action', kind, actor_name: 'Fictional registrar',
      before_state: { version: 1 }, after_state: { version: 2 }, time_source: 'server',
      occurred_at_ms: 1730000000000, received_at_ms: 1730000000000 }],
  }) }
}

test('filters team cards by participant and shows the read-only registration summary and team history', async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path === '/api/admin/contests/contest-1/teams') return { ok: true, json: async () => ({ teams, material_types: [{ key: 'TRD' }] }) }
    if (path === '/api/admin/contests/contest-1/teams/team-1/state') return teamState('registration.edit')
    throw new Error(`Unexpected request: ${path}`)
  })
  vi.stubGlobal('fetch', fetchMock)
  const { rerender } = render(<Teams contestId="contest-1" displayOffsetMinutes={180} />)
  expect(await screen.findByText('007 · Byte Bards')).toBeTruthy()
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search teams' }), { target: { value: 'Zhou' } })
  expect(screen.getByText('007 · Byte Bards')).toBeTruthy()
  expect(screen.queryByText('013 · Stack Pilots')).toBeNull()
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search teams' }), { target: { value: '' } })
  fireEvent.click(screen.getByRole('button', { name: 'Remaining' }))
  expect(screen.queryByText('007 · Byte Bards')).toBeNull()
  expect(screen.getByText('013 · Stack Pilots')).toBeTruthy()

  rerender(<Teams contestId="contest-1" selectedTeamId="team-1" displayOffsetMinutes={180} />)
  expect(await screen.findByText('Replacement: Mina Zhou (Approved)')).toBeTruthy()
  expect(screen.getByText('Received materials').nextElementSibling?.textContent).toBe('TRD')
  expect(screen.getByText('Registrar comment').nextElementSibling?.textContent).toBe('Needs a quiet room')
  expect(screen.getByText('Auto comment').nextElementSibling?.textContent).toContain('Irene Mercer → Mina Zhou')
  expect(await screen.findByText(/Fictional registrar · registration.edit/)).toBeTruthy()
  await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(2))
  expect(screen.queryByRole('button', { name: 'Edit' })).toBeNull()
})

test('one Refresh updates the team card and its history while retaining the selected team', async () => {
  let version = 0
  const fetchMock = vi.fn(async (path: string) => {
    if (path === '/api/admin/contests/contest-1/teams') return { ok: true, json: async () => ({
      teams: [{ ...teams[0], free_comment: version ? 'Updated note' : 'Needs a quiet room' }], material_types: [],
    }) }
    if (path === '/api/admin/contests/contest-1/teams/team-1/state') return teamState(version ? 'registration.edit' : 'registration.confirm')
    throw new Error(`Unexpected request: ${path}`)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<Teams contestId="contest-1" selectedTeamId="team-1" displayOffsetMinutes={180} />)
  expect(await screen.findByText(/Fictional registrar · registration.confirm/)).toBeTruthy()
  expect(screen.getAllByRole('button', { name: 'Refresh' })).toHaveLength(1)
  expect(screen.getByText(/^Updated:/)).toBeTruthy()

  version = 1
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  await waitFor(() => expect(screen.getByText('Registrar comment').nextElementSibling?.textContent).toBe('Updated note'))
  expect(await screen.findByText(/Fictional registrar · registration.edit/)).toBeTruthy()
  expect(screen.queryByText(/Fictional registrar · registration.confirm/)).toBeNull()
  expect(fetchMock).toHaveBeenCalledTimes(4)
})

test('post-save notice follows the saved registration through Sheets delivery', async () => {
  let version = 2
  let sheetsState = 'delivered'
  const fetchMock = vi.fn(async (path: string, options?: RequestInit) => {
    if (path === '/api/admin/contests/contest-1/teams') return { ok: true, json: async () => ({
      teams: [{ ...teams[0], registration_version: version, source_revision: 1, sheets_state: sheetsState }], material_types: [],
    }) }
    if (path === '/api/admin/contests/contest-1/teams/team-1/registration' && options?.method === 'POST') {
      version = 3
      sheetsState = 'pending'
      return { ok: true, json: async () => ({ outcome: 'accepted' }) }
    }
    if (path === '/api/admin/contests/contest-1/teams/team-1/state') return teamState('registration.edit')
    throw new Error(`Unexpected request: ${path}`)
  })
  vi.stubGlobal('fetch', fetchMock)
  const props = { contestId: 'contest-1', selectedTeamId: 'team-1', displayOffsetMinutes: 180, csrfToken: 'csrf' }
  const { rerender } = render(<Teams {...props} editing />)
  fireEvent.change(await screen.findByRole('textbox', { name: 'Registrar comment' }), { target: { value: 'New note' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save registration' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith(
    '/api/admin/contests/contest-1/teams/team-1/registration', expect.objectContaining({ method: 'POST' }),
  ))
  rerender(<Teams {...props} />)
  expect(await screen.findByText('Saved on server. Google Sheets delivery is pending.')).toBeTruthy()

  sheetsState = 'delivered'
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  expect(await screen.findByText('Saved on server and delivered to Google Sheets.')).toBeTruthy()
  expect(screen.queryByText('Saved on server. Google Sheets delivery is pending.')).toBeNull()

  sheetsState = 'blocked'
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  expect(await screen.findByText('Saved on server. Google Sheets delivery needs attention.')).toBeTruthy()
})

test('Teams polls every 15 seconds only while visible and keeps search on refresh', async () => {
  let version = 0
  let poll: () => void = () => { throw new Error('Polling was not configured') }
  const realSetInterval = window.setInterval.bind(window)
  const realClearInterval = window.clearInterval.bind(window)
  const interval = vi.spyOn(window, 'setInterval').mockImplementation((callback, delay) => {
    if (delay === 15_000) {
      poll = callback as () => void
      return 1
    }
    return realSetInterval(callback, delay)
  })
  vi.spyOn(window, 'clearInterval').mockImplementation((id) => {
    if (id !== 1) realClearInterval(id)
  })
  const fetchMock = vi.fn(async () => ({ ok: true, json: async () => ({
    teams: [{ ...teams[0], name: version ? 'Updated Bards' : 'Byte Bards' }], material_types: [],
  }) }))
  vi.stubGlobal('fetch', fetchMock)
  render(<Teams contestId="contest-1" displayOffsetMinutes={180} />)
  expect(await screen.findByText('007 · Byte Bards')).toBeTruthy()
  expect(interval).toHaveBeenCalledWith(expect.any(Function), 15_000)
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search teams' }), { target: { value: '007' } })

  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
  await act(async () => { poll() })
  expect(fetchMock).toHaveBeenCalledTimes(1)
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' })
  version = 1
  await act(async () => { poll() })
  expect(await screen.findByText('007 · Updated Bards')).toBeTruthy()
  expect(screen.getByRole('searchbox', { name: 'Search teams' })).toHaveProperty('value', '007')
  expect(fetchMock).toHaveBeenCalledTimes(2)
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
  fireEvent(document, new Event('visibilitychange'))
  expect(fetchMock).toHaveBeenCalledTimes(2)
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' })
  version = 2
  fireEvent(document, new Event('visibilitychange'))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(3))
})

test('shows independent team states and server-ordered migration, actions and service history after refresh', async () => {
  let enabled = false
  const history = [
    { id: 'legacy', source: 'legacy', kind: 'registration.confirm', actor_name: 'Old registrar',
      time_source: 'server', occurred_at_ms: 0, received_at_ms: 0, after_state: { version: 1 } },
    { id: 'initial', source: 'migration', kind: 'registration.initial', actor_name: 'System',
      time_source: 'migration', occurred_at_ms: 1000, received_at_ms: 1000, sequence: 1 },
    { id: 'edit', source: 'action', kind: 'registration.changed', operation_kind: 'comment.update',
      actor_name: 'Remote registrar', time_source: 'device', occurred_at_ms: 0, received_at_ms: 3000, sequence: 2 },
    { id: 'delivery', source: 'service', kind: 'sheets.delivery', actor_name: 'Sheets',
      time_source: 'server', occurred_at_ms: 4000, received_at_ms: 4000, outcome: 'blocked' },
  ]
  vi.stubGlobal('fetch', async (path: string) => {
    if (path.endsWith('/teams')) return { ok: true, json: async () => ({ teams, material_types: [] }) }
    if (path.endsWith('/teams/team-1/state')) return { ok: true, json: async () => ({
      contest_id: 'contest-1', team_id: 'team-1', registration_id: 'reg-1', registration_version: 5,
      hall_admission_enabled: enabled, last_sequence: 2, latest_admission: null, active_disqualification: null, history,
    }) }
    throw new Error(path)
  })
  render(<Teams contestId="contest-1" selectedTeamId="team-1" displayOffsetMinutes={180} />)
  expect(await screen.findByText('Hall admission disabled')).toBeTruthy()
  expect(screen.getByText('No active disqualification')).toBeTruthy()
  expect(screen.getByText('Registered')).toBeTruthy()
  expect(screen.getByText(/Initial transfer/)).toBeTruthy()
  expect(screen.getByText(/Old registrar · registration.confirm/)).toBeTruthy()
  expect(screen.getByText(/Sheets · sheets.delivery/).textContent).toContain('blocked')
  expect(screen.getByText(/Remote registrar · comment.update/).textContent).toContain('01.01.70 03:00:00 UTC+3')
  expect(screen.getByText(/Received.*01.01.70 03:00:03 UTC\+3/)).toBeTruthy()
  expect(screen.getAllByText(/Server time/).length).toBeGreaterThan(0)
  enabled = true
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  expect(await screen.findByText('Not admitted')).toBeTruthy()
  expect(screen.getAllByText(/Remote registrar · comment.update/)).toHaveLength(1)
})
