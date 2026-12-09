import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { BadgeRequests } from './BadgeRequests'
import { BadgeHistory } from './BadgeHistory'
import { BadgeOverview } from './BadgeOverview'
import { BadgeRequestCard } from './BadgeRequestCard'
import { BadgeRequestForm } from './BadgeRequestForm'
import { BadgeStatusEditor } from './BadgeStatusEditor'
import { BADGE_STATUSES } from './badgeTypes'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const request = {
  id: '00000000-0000-4000-8000-000000000001',
  category: { id: 'category-id', name: 'Guest', color_hex: '#ffb916' },
  number: '☆007', name: 'Fictional', surname: '佐藤', univ: 'Example University', team: 'Team ☆',
  source: 'manual', created_by_name: 'Registrar#1234', contest_name: null,
  status: 'Pending', intended_status: 'Pending', version: 1, cancellation_queued: false,
  delivery: 'pending', delivery_reason: null, created_at: '2026-12-09T01:00:00.000Z',
  last_updated_at: '2026-12-09T01:00:00.000Z', by_whom: 'Registrar#1234',
}

test('all badge statuses and delivery states use distinct Android vector icons', () => {
  const statusPaths = new Set<string>()
  for (const status of BADGE_STATUSES) {
    const view = render(<BadgeRequestCard request={{ ...request, status }} displayOffsetMinutes={180} />)
    statusPaths.add(view.container.querySelector('.badge-card-status path')?.getAttribute('d') ?? '')
    view.unmount()
  }
  expect(statusPaths.size).toBe(BADGE_STATUSES.length)
  const deliveryPaths = new Set<string>()
  for (const delivery of ['local', 'pending', 'delivered', 'blocked']) {
    const view = render(<BadgeRequestCard request={{ ...request, delivery }} displayOffsetMinutes={180} />)
    deliveryPaths.add(view.container.querySelector('.badge-card-delivery path')?.getAttribute('d') ?? '')
    view.unmount()
  }
  expect(deliveryPaths.size).toBe(4)
})

test('badge list keeps business and delivery states separate, filters and opens read-only details', async () => {
  const fetchMock = vi.fn(async (path: string) => {
    if (path.startsWith('/api/admin/badges/requests?')) {
      const params = new URL(path, 'http://localhost').searchParams
      return { ok: true, json: async () => ({ requests: params.get('search') === 'missing' ? [] : [request], next_cursor: null }) }
    }
    if (path === `/api/admin/badges/requests/${request.id}`) return { ok: true, json: async () => ({
      ...request, history: [{ id: 'event-1', action: 'created', status: 'Pending', actor: 'Registrar#1234', created_at: request.created_at }],
    }) }
    throw new Error(`Unexpected request: ${path}`)
  })
  vi.stubGlobal('fetch', fetchMock)
  const { rerender } = render(<BadgeRequests csrfToken="csrf-test" displayOffsetMinutes={180} onDraftCleared={() => {}} />)
  expect(await screen.findByText('☆007 · Fictional 佐藤')).toBeTruthy()
  expect(screen.getByText('At server · on way to Sheets')).toBeTruthy()
  expect(document.querySelector('.badge-card-status')?.textContent).toBe('Pending')
  expect(document.querySelector('.badge-card-status svg path')).toBeTruthy()
  expect(document.querySelector('.badge-card-delivery svg path')).toBeTruthy()
  expect(screen.getByRole('link', { name: /Guest/ }).getAttribute('href')).toBe(`#/badges/requests/${request.id}`)

  fireEvent.change(screen.getByRole('searchbox', { name: 'Search requests' }), { target: { value: 'missing' } })
  expect(await screen.findByText('No matching requests.')).toBeTruthy()
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search requests' }), { target: { value: '' } })
  expect(await screen.findByText('☆007 · Fictional 佐藤')).toBeTruthy()
  rerender(<BadgeRequests selectedId={request.id} csrfToken="csrf-test" displayOffsetMinutes={180} onDraftCleared={() => {}} />)
  expect(await screen.findByText('Status history')).toBeTruthy()
  expect(screen.getByText('Team ☆')).toBeTruthy()
  expect(screen.getByText(request.id)).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Change status' })).toBeTruthy()
})

test('admin creates a manual badge request using category and printable fields', async () => {
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/admin/badges/overview') return { ok: true, json: async () => ({ sheet: { id: 'sheet-id' } }) }
    if (path === '/api/admin/badges/sheet-id/categories') return { ok: true, json: async () => [request.category] }
    if (path === '/api/admin/badges/requests' && init?.method === 'POST') return { ok: true, json: async () => ({ id: request.id }) }
    throw new Error(`Unexpected request: ${path}`)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<BadgeRequestForm csrfToken="csrf-test" onDraftCleared={() => {}} />)
  fireEvent.change(await screen.findByRole('combobox', { name: 'Category' }), { target: { value: request.category.id } })
  fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'Fictional' } })
  fireEvent.click(screen.getByRole('button', { name: 'Add star to number' }))
  fireEvent.click(screen.getByRole('button', { name: 'Create request' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/badges/requests', expect.objectContaining({ method: 'POST' })))
  const body = JSON.parse((fetchMock.mock.calls.find((call) => call[0] === '/api/admin/badges/requests')?.[1] as RequestInit).body as string)
  expect(body).toMatchObject({ category_id: request.category.id, number: '☆', name: 'Fictional', surname: null })
  expect(body.id).toBeTruthy()
})

test('admin can choose any different confirmed badge status and sends versioned action', async () => {
  const fetchMock = vi.fn(async () => ({ ok: true, json: async () => ({ ...request }) }))
  vi.stubGlobal('fetch', fetchMock)
  const saved = vi.fn()
  render(<BadgeStatusEditor request={{ ...request, delivery: 'delivered' }} csrfToken="csrf-test" onClose={() => {}} onSaved={saved} onRefresh={() => {}} />)
  expect(screen.getByRole('button', { name: 'Pending, current status' }).hasAttribute('disabled')).toBe(true)
  fireEvent.click(screen.getByRole('button', { name: 'Handed out' }))
  fireEvent.click(screen.getByRole('button', { name: 'Save status' }))
  await waitFor(() => expect(saved).toHaveBeenCalledTimes(1))
  const [path, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit]
  expect(path).toBe(`/api/admin/badges/requests/${request.id}/status`)
  expect(init.headers).toMatchObject({ 'X-CSRF-Token': 'csrf-test' })
  expect(JSON.parse(init.body as string)).toMatchObject({ expected_version: 1, status: 'Handed out' })
})

test('badge history loads older pages and links request events to their details', async () => {
  const fetchMock = vi.fn(async (path: string) => ({ ok: true, json: async () => path.includes('before_ms=')
    ? { events: [{ id: 'event-2', source: 'catalog', action: 'categories_changed', actor_name: 'admin:root', request_id: null,
      before_state: [], after_state: [{ name: 'Guest' }], created_at_ms: 1730000000000 }], next_cursor: null }
    : { events: [{ id: 'event-1', source: 'request', action: 'created', actor_name: 'Registrar#1234', request_id: request.id,
      before_state: null, after_state: { status: 'Pending' }, created_at_ms: 1730000001000 }],
      next_cursor: { before_ms: 1730000001000, before_id: 'event-1' } } }))
  vi.stubGlobal('fetch', fetchMock)
  render(<BadgeHistory displayOffsetMinutes={180} />)
  expect(await screen.findByText(/Registrar#1234 · created/)).toBeTruthy()
  expect(screen.getByRole('link', { name: 'Open request' }).getAttribute('href')).toBe(`#/badges/requests/${request.id}`)
  fireEvent.click(screen.getByRole('button', { name: 'Show more' }))
  expect(await screen.findByText(/admin:root · categories changed/)).toBeTruthy()
  await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(2))
})

test('badge overview shows one spreadsheet link and separate delivery health', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => ({
    sheet: { id: 'sheet-id', spreadsheet_id: 'TEST_BADGES', sheet_gid: 7 },
    total_requests: 12, pending_requests: 2, awaiting_pickup_requests: 1,
    blocked_deliveries: 1, pending_deliveries: 0, sending_deliveries: 0,
    last_successful_delivery_ms: 1730000000000,
  }) })))
  render(<BadgeOverview displayOffsetMinutes={180} />)
  expect(await screen.findByText('12')).toBeTruthy()
  expect(screen.getByText('Needs attention')).toBeTruthy()
  expect(screen.getByRole('link', { name: /Open in Google Sheets/ }).getAttribute('href'))
    .toBe('https://docs.google.com/spreadsheets/d/TEST_BADGES/edit#gid=7')
})
