import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { History } from './History'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('contest History loads older audit pages and Refresh starts from the newest page', async () => {
  const first = { id: 'event-2', source: 'registration', action: 'registration.edit', actor_name: 'Fictional registrar',
    team_number: '007', before_state: { comment: 'Old' }, after_state: { comment: 'New' }, created_at_ms: 1730000000000 }
  const older = { ...first, id: 'event-1', action: 'registration.confirm', before_state: null, created_at_ms: 1720000000000 }
  const rejected = { ...first, id: 'attempt-1', source: 'operation_attempt', action: 'comment.update (rejected)',
    before_state: null, after_state: null, details_state: { result: { reason: 'permission_denied' } }, created_at_ms: 1710000000000 }
  const cursor = { before_ms: first.created_at_ms, before_id: first.id }
  const fetchMock = vi.fn(async (path: string) => {
    const url = new URL(path, 'http://localhost')
    expect(url.pathname).toBe('/api/admin/audit')
    expect(url.searchParams.get('contest_id')).toBe('contest-1')
    const olderPage = url.searchParams.has('before_ms')
    if (olderPage) {
      expect(url.searchParams.get('before_ms')).toBe(String(cursor.before_ms))
      expect(url.searchParams.get('before_id')).toBe(cursor.before_id)
    }
    return { ok: true, json: async () => olderPage
      ? { events: [older, rejected], next_cursor: null }
      : { events: [first], next_cursor: cursor } }
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<History contestId="contest-1" />)

  expect(await screen.findByText(/Fictional registrar · registration.edit/)).toBeTruthy()
  expect(screen.getByText(/^Updated:/)).toBeTruthy()
  fireEvent.click(screen.getByText(/Fictional registrar · registration.edit/))
  expect(screen.getByText('Before').nextElementSibling?.textContent).toContain('Old')
  expect(screen.getByText('After').nextElementSibling?.textContent).toContain('New')

  fireEvent.click(screen.getByRole('button', { name: 'Show more' }))
  expect(await screen.findByText(/Fictional registrar · registration.confirm/)).toBeTruthy()
  fireEvent.click(screen.getByText(/Fictional registrar · comment.update \(rejected\)/))
  expect(screen.getByText('Details').nextElementSibling?.textContent).toContain('permission_denied')
  expect(screen.queryByRole('button', { name: 'Show more' })).toBeNull()
  expect(fetchMock).toHaveBeenCalledTimes(2)

  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  await waitFor(() => expect(screen.queryByText(/Fictional registrar · registration.confirm/)).toBeNull())
  expect(screen.queryByText(/Fictional registrar · comment.update \(rejected\)/)).toBeNull()
  expect(fetchMock).toHaveBeenCalledTimes(3)
  expect(screen.getByRole('button', { name: 'Show more' })).toBeTruthy()
})

test('contest History identifies badge request actions without changing registration actions', async () => {
  const event = { id: 'badge-1', source: 'badge_request', action: 'created', actor_name: 'Registrar#1234',
    team_number: '004', before_state: null, after_state: { status: 'Pending' }, created_at_ms: 1730000000000 }
  vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => ({
    events: [
      event,
      { ...event, id: 'badge-2', action: 'cancel_queued' },
      { ...event, id: 'registration-1', source: 'registration', action: 'registration.edit' },
    ],
    next_cursor: null,
  }) })))
  render(<History contestId="contest-1" />)

  expect(await screen.findByText(/Registrar#1234 · Badge request: created · 004/)).toBeTruthy()
  expect(screen.getByText(/Registrar#1234 · Badge request: cancel queued · 004/)).toBeTruthy()
  expect(screen.getByText(/Registrar#1234 · registration.edit · 004/)).toBeTruthy()
})
