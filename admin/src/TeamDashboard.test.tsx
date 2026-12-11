import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { App } from './App'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); window.history.replaceState(null, '', '/') })

const contest = { id: 'abc', name: 'Final', badge_sheet_id: null, materials: [] }
const teams = ['007', '008', '009', '010'].map((id, i) => ({
  id, number: id, name: 'Team ' + id, univ: 'West', slots: [], registration_id: i < 2 ? 'reg-' + id : null,
  organizer_comment: '', free_comment: '', participant_changes: [], received_materials: [],
}))
const teamStates = {
  '007': { admitted: true, disqualified: true },
  '008': { admitted: false, disqualified: false },
  '009': { admitted: true, disqualified: false },
  '010': { admitted: false, disqualified: false },
}
const stats = { ...contest, total_teams: 4, registered_teams: 2, registered_with_comment: 0, unregistered_teams: 2,
  admitted_teams: 2, registered_not_admitted: 1, admitted_not_registered: 1, disqualified_teams: 1 }

const decision = { id: 'ban-a', kind: 'disqualification.applied', reason: 'Eligibility', source: 'action', actor_name: 'Alice',
  occurred_at_ms: 1000, received_at_ms: 2000, time_source: 'server' }
const admission = { id: 'passage', kind: 'admission.marked', source: 'exception', actor_name: 'Bob', occurred_at_ms: 3000,
  received_at_ms: 6000, time_source: 'device', warnings: ['disqualified_offline'], disqualification_id: 'ban-a' }
function openDashboard(card = { has_violation: false, latest_admission: null as typeof admission | null,
  active_disqualification: decision as typeof decision | null, history: [] as (typeof admission | typeof decision)[] }) {
  window.history.replaceState(null, '', '/#/contests/abc/overview')
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    if (url === '/api/admin/session') return Response.json({ admin: { id: 'root', username: 'root' }, csrf_token: 'csrf' })
    if (url === '/api/admin/contests') return Response.json([contest, { ...contest, id: 'def', name: 'Other' }])
    if (url === '/api/admin/dashboard?contest_id=abc') return Response.json({
      contests: [{ ...stats, teams_with_violation: Number(card.has_violation) }, { ...stats, id: 'def', total_teams: 99 }], queue: [], audit: [], integration: {},
    })
    if (url === '/api/admin/contests/abc/teams') return Response.json({ teams, team_states: {
      ...teamStates, '007': { ...teamStates['007'], has_violation: card.has_violation } }, material_types: [] })
    if (url === '/api/admin/contests/def/teams') return Response.json({ teams: [{ ...teams[0], name: 'Other team' }], material_types: [] })
    if (url === '/api/admin/contests/abc/teams/007/state') return Response.json({ contest_id: 'abc', team_id: '007', registration_id: 'reg-007',
      hall_admission_enabled: true, ...card })
    return new Response(null, { status: 404 })
  }))
  render(<App />)
}

async function followCount(label: string, expected: string[]) {
  const link = await screen.findByRole('link', { name: label + ' ' + expected.length })
  fireEvent.click(link)
  await screen.findByRole('searchbox')
  expect(screen.getAllByRole('link', { name: /^\d{3} · Team/ }).map(item => item.textContent?.slice(0, 3))).toEqual(expected)
}

test('each contest counter opens the corresponding teams and the three filters compose with search', async () => {
  openDashboard()
  for (const [label, ids] of [
    ['Total teams', ['007', '008', '009', '010']],
    ['Registered (total)', ['007', '008']],
    ['Not registered', ['009', '010']],
    ['Admitted', ['007', '009']],
    ['Registered without admission', ['008']],
    ['Admitted without registration', ['009']],
  ] as const) {
    await followCount(label, [...ids])
    fireEvent.click(screen.getByRole('link', { name: 'Overview' }))
  }
  await followCount('Active disqualifications', ['007'])
  fireEvent.click(screen.getByRole('button', { name: 'Registered' }))
  fireEvent.change(screen.getByLabelText('Hall admission'), { target: { value: 'true' } })
  fireEvent.change(screen.getByRole('searchbox'), { target: { value: '008' } })
  await screen.findByText('No matching teams.')
  fireEvent.change(screen.getByRole('searchbox'), { target: { value: '' } })
  fireEvent.click(screen.getByRole('link', { name: /007 · Team/ }))
  fireEvent.click(await screen.findByRole('link', { name: '← Teams' }))
  await screen.findByRole('searchbox')
  expect(screen.getByRole('button', { name: 'Registered' }).getAttribute('aria-pressed')).toBe('true')
  expect((screen.getByLabelText('Hall admission') as HTMLSelectElement).value).toBe('true')
  expect((screen.getByLabelText('Disqualification') as HTMLSelectElement).value).toBe('true')
  fireEvent.change(screen.getByLabelText('Disqualification'), { target: { value: 'false' } })
  await waitFor(() => expect(screen.queryByText('007 · Team 007')).toBeNull())
  expect(screen.getByText('No matching teams.')).toBeTruthy()
})

test.each(['cancel admission', 'lift disqualification'])('offline warning clears after %s and preserves the original decision', async resolution => {
  const card = { has_violation: true, latest_admission: admission as typeof admission | null,
    active_disqualification: decision as typeof decision | null, history: [decision, admission] }
  openDashboard(card)
  await followCount('Offline admission violations', ['007'])
  fireEvent.click(screen.getByRole('link', { name: /007 · Team 007.*Offline admission/ }))
  const warning = await screen.findByRole('alert', { name: 'Offline admission violation' })
  expect(warning.textContent).toContain('Bob')
  expect(warning.textContent).toContain('Eligibility')
  card.has_violation = false
  if (resolution === 'cancel admission') card.latest_admission = null
  else card.active_disqualification = null
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  await waitFor(() => expect(screen.queryByRole('alert', { name: 'Offline admission violation' })).toBeNull())
  if (resolution === 'lift disqualification') {
    card.active_disqualification = { ...decision, id: 'ban-b', actor_name: 'Carol', reason: 'Later restriction' }
    card.history.push(card.active_disqualification)
    fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
    await screen.findByText(/Disqualified · Later restriction/)
    expect(screen.queryByRole('alert', { name: 'Offline admission violation' })).toBeNull()
  }
  const summary = screen.getByText(/Bob · admission.marked/)
  fireEvent.click(summary)
  const passage = within(summary.closest('details')!)
  expect(passage.getByText(/Alice.*Eligibility/).textContent).toContain('03:00:01')
  expect(passage.getByText(/ban-a/)).toBeTruthy()
  expect(passage.getByText(/Received .*03:00:02/)).toBeTruthy()
  expect(passage.getByText(/Received .*03:00:06/)).toBeTruthy()
  expect(passage.queryByText(/Carol/)).toBeNull()
  fireEvent.click(screen.getByRole('link', { name: '← Teams' }))
  await screen.findByText('No matching teams.')
  fireEvent.click(screen.getByRole('link', { name: 'Overview' }))
  await screen.findByText('Total teams')
  expect(screen.queryByRole('link', { name: /Offline admission violations/ })).toBeNull()
})
