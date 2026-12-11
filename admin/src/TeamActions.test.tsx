import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { TeamStateCard } from './TeamStateCard'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks() })

const entry = { id: 'event', kind: 'disqualification.applied', reason: 'Invalid ID', actor_name: 'admin:legacy',
  time_source: 'server', occurred_at_ms: 1000, received_at_ms: 1000, source: 'action', sequence: 1 }
const base = { team_id: 't', contest_id: 'c', registration_id: null, registration_version: null,
  last_sequence: 0, latest_admission: null, active_disqualification: null, hall_admission_enabled: false, history: [] }
function renderCard(card: object) {
  const posts: RequestInit[] = []
  const refresh = vi.fn()
  vi.stubGlobal('fetch', async (path: string, options: RequestInit) => {
    if (path === '/api/admin/contests/c/teams/t/state') return Response.json(card)
    if (path === '/api/admin/contests/c/teams/t/actions' && options.method === 'POST') {
      posts.push(options)
      return Response.json({ outcome: 'accepted', sequence: 2 })
    }
    throw new Error(path)
  })
  render(<TeamStateCard teamId="t" contestId="c" displayOffsetMinutes={180} refreshKey={0}
    csrfToken="secret" onUpdatedAt={vi.fn()} onRefresh={refresh} />)
  return { posts, refresh }
}

test.each([
  ['Disqualify team', 'disqualification.apply', base],
  ['Lift disqualification', 'disqualification.lift', { ...base, registration_id: 'r', last_sequence: 1, active_disqualification: entry, history: [entry] }],
] as const)('%s requires a reason and explicit confirmation', async (label, kind, card) => {
  const { posts, refresh } = renderCard(card)
  const confirmation = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true)
  fireEvent.click(await screen.findByText('Additional actions'))
  const button = screen.getByRole('button', { name: label })
  const input = screen.getByRole('textbox')
  fireEvent.change(input, { target: { value: '  ' } })
  expect(button).toHaveProperty('disabled', true)
  fireEvent.change(input, { target: { value: '  Reviewed  ' } })
  fireEvent.click(button)
  expect(posts).toHaveLength(0)
  fireEvent.click(button)
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce())
  expect(confirmation).toHaveBeenCalledTimes(2)
  expect(posts[0].headers).toMatchObject({ 'X-CSRF-Token': 'secret' })
  expect(JSON.parse(String(posts[0].body))).toMatchObject({ observed_sequence: card.last_sequence, kind, confirmed: true, reason: 'Reviewed' })
})

test('admit a registered team in one step', async () => {
  const { posts, refresh } = renderCard({ ...base, hall_admission_enabled: true, registration_id: 'r', last_sequence: 4 })
  fireEvent.click(await screen.findByRole('button', { name: 'Admit team' }))
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce())
  expect(JSON.parse(String(posts[0].body))).toMatchObject({ kind: 'admission.mark', observed_sequence: 4, confirm_unregistered: false, confirm_repeat: false })
})

test('shows both warnings and records both confirmations for a repeated admission without registration', async () => {
  const { posts, refresh } = renderCard({ ...base, hall_admission_enabled: true, last_sequence: 1,
    latest_admission: { ...entry, kind: 'admission.marked', actor_name: 'Gate 1' } })
  const button = await screen.findByRole('button', { name: 'Admit anyway' })
  expect(screen.getByText('This team has not registered.')).toBeTruthy()
  expect(screen.getByText(/Already admitted by Gate 1/).textContent).toContain('01.01.70 03:00:01')
  fireEvent.click(button)
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce())
  expect(JSON.parse(String(posts[0].body))).toMatchObject({ kind: 'admission.mark', observed_sequence: 1, confirm_unregistered: true, confirm_repeat: true })
})

test('a ban blocks admission and retains both warnings with the previous actor and time', async () => {
  renderCard({ ...base, hall_admission_enabled: true, active_disqualification: entry,
    latest_admission: { ...entry, kind: 'admission.marked', actor_name: 'Gate 2' } })
  expect(await screen.findByText(/Disqualified · Invalid ID/)).toBeTruthy()
  expect(screen.queryByRole('button', { name: /Admit/ })).toBeNull()
  expect(screen.getByText('This team has not registered.')).toBeTruthy()
  expect(screen.getByText(/Already admitted by Gate 2/).textContent).toContain('01.01.70 03:00:01')
})

test('retrying an uncertain admin admission preserves its original ID and confirmation', async () => {
  const attempts: unknown[] = []
  const refresh = vi.fn()
  vi.stubGlobal('fetch', async (path: string, options: RequestInit) => {
    if (path.endsWith('/state')) return Response.json({ ...base, hall_admission_enabled: true })
    attempts.push(JSON.parse(String(options.body)))
    if (attempts.length === 1) throw new Error('Connection lost')
    return Response.json({ outcome: 'accepted', sequence: 1 })
  })
  render(<TeamStateCard teamId="t" contestId="c" displayOffsetMinutes={180} refreshKey={0}
    csrfToken="secret" onUpdatedAt={vi.fn()} onRefresh={refresh} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Admit anyway' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Retry request' }))
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce())
  expect(attempts).toHaveLength(2)
  expect(attempts[0]).toEqual(attempts[1])
})

test('cancel all active admissions with a confirmed reason, including during a ban', async () => {
  vi.spyOn(window, 'confirm').mockReturnValue(true)
  const { posts, refresh } = renderCard({ ...base, hall_admission_enabled: true, last_sequence: 3, active_disqualification: entry,
    latest_admission: { ...entry, kind: 'admission.marked', actor_name: 'Gate 1' } })
  const cancel = await screen.findByRole('button', { name: 'Cancel all admissions' })
  expect(cancel).toHaveProperty('disabled', true)
  const reason = screen.getByRole('textbox', { name: 'Reason for cancelling admission' })
  fireEvent.change(reason, { target: { value: '  ' } })
  expect(cancel).toHaveProperty('disabled', true)
  fireEvent.change(reason, { target: { value: 'Wrong number' } })
  fireEvent.click(cancel)
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce())
  expect(JSON.parse(String(posts[0].body))).toMatchObject({ kind: 'admission.cancel', observed_sequence: 3, confirmed: true, reason: 'Wrong number' })
})

test('a delayed mark remains visible in history without offering to cancel it again', async () => {
  renderCard({ ...base, hall_admission_enabled: true, registration_id: 'r', last_sequence: 4,
    history: [{ ...entry, kind: 'admission.marked', late: true, actor_name: 'Gate 1' }] })
  expect(await screen.findByText('Late offline admission. The cancellation remains in effect.')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Admit team' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Cancel all admissions' })).toBeNull()
})

test('a failed poll and an intervening team event preserve the pending request until a definitive result', async () => {
  const attempts: string[] = []
  const updated = vi.fn()
  const refresh = vi.fn()
  let sequence = 0
  vi.stubGlobal('fetch', async (path: string, options: RequestInit) => {
    if (path.endsWith('/state')) {
      if (sequence === 1) throw new Error('Poll failed')
      return Response.json({ ...base, hall_admission_enabled: true, last_sequence: sequence,
        registration_id: sequence ? 'r' : null })
    }
    attempts.push(String(options.body))
    if (attempts.length === 1) throw new Error('Lost reply')
    return Response.json({ outcome: 'accepted', sequence: 1 })
  })
  const card = () => <TeamStateCard teamId="t" contestId="c" displayOffsetMinutes={180} refreshKey={sequence}
    csrfToken="secret" onUpdatedAt={updated} onRefresh={refresh} />
  const { rerender } = render(card())
  fireEvent.click(await screen.findByRole('button', { name: 'Admit anyway' }))
  await screen.findByRole('button', { name: 'Retry request' })
  sequence = 1
  rerender(card())
  await waitFor(() => expect(updated).toHaveBeenLastCalledWith(null))
  expect(screen.getByRole('button', { name: 'Retry request' })).toBeTruthy()
  sequence = 2
  rerender(card())
  await screen.findByText('Registered')
  expect(screen.queryByRole('button', { name: /Admit/ })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Retry request' }))
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce())
  expect(attempts).toHaveLength(2)
  expect(attempts[1]).toBe(attempts[0])
  expect(screen.getByRole('button', { name: 'Admit team' })).toHaveProperty('disabled', false)
})
