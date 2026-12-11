import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { App } from './App'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  window.history.replaceState(null, '', '/')
})

const contest = '00000000-0000-4000-8000-000000000001'
const base = `/api/admin/contests/${contest}`

function overview(problems: object[] = []) {
  const posts: unknown[] = []
  vi.stubGlobal('fetch', async (url: string, options?: RequestInit) => {
    if (options?.method === 'POST') {
      posts.push([url, new Headers(options.headers).get('X-CSRF-Token'), JSON.parse(String(options.body))])
      if (url === `${base}/event-export/preview`) return Response.json({
        sheet: { title: 'Check-in 2026', gid: 12, spreadsheet_id: 'TEST_ID' },
        checkin: { number: 'No.', registration_status: 'STATUS', material_columns: ['TRD'] },
        team_count: 12, digest: 'hash', problems,
        columns: [
          { field: 'HALL_ADMITTED', header: 'Entrance', column: 'K', create: false },
          { field: 'DISQUALIFICATION_REASON', header: 'DISQUALIFICATION_REASON', column: 'L', create: true },
        ],
      })
    }
    if (url === '/api/admin/session') return Response.json({
      admin: { id: 'admin', username: 'operator', is_superadmin: false, disabled: false }, csrf_token: 'csrf',
    })
    if (url === '/api/admin/initial-setup') return Response.json({ needs_setup: false })
    if (url === '/api/admin/accounts') return Response.json([])
    if (url === '/api/admin/contests') return Response.json([{ id: contest, name: 'Contest', materials: [] }])
    if (url === `${base}/hall-admission`) return Response.json({ hall_admission_enabled: false })
    if (url.startsWith('/api/admin/dashboard')) return Response.json({
      contests: [], queue: [], badge_queue: [], unresolved_conflicts: [], audit: [], registrars: [],
      integration: { checkin_credentials_configured: true, checkin_last_successful_delivery_ms: null, badges_delivery_available: false },
    })
    throw new Error(url)
  })
  window.history.replaceState(null, '', `/#/contests/${contest}/overview`)
  render(<App />)
  return posts
}

async function chooseColumns() {
  fireEvent.click(await screen.findByRole('button', { name: 'Configure event export' }))
  const panel = within(screen.getByRole('region', { name: 'Event export' }))
  expect(panel.getAllByRole('checkbox')).toHaveLength(5)
  expect(panel.getByRole<HTMLButtonElement>('button', { name: 'Preview export' }).disabled).toBe(true)
  fireEvent.click(panel.getByRole('checkbox', { name: /Hall admission$/ }))
  fireEvent.change(panel.getByLabelText('Column for Hall admission'), { target: { value: 'Entrance' } })
  expect(panel.queryByText(/can read disqualification reasons/)).toBeNull()
  fireEvent.click(panel.getByRole('checkbox', { name: 'Disqualification reason' }))
  expect(panel.getByText(/can read disqualification reasons/)).toBeTruthy()
  return panel
}

test('selected columns, CHECK-IN bindings and visibility are reviewed without changing the sheet', async () => {
  const posts = overview()
  const panel = await chooseColumns()
  expect(posts).toEqual([])
  for (let i = 0; i < 2; i++) {
    fireEvent.click(panel.getByRole('button', { name: 'Preview export' }))
    expect(await panel.findByRole('link', { name: 'Check-in 2026' })).toHaveProperty('href', 'https://docs.google.com/spreadsheets/d/TEST_ID/edit#gid=12')
    expect(panel.getByText(/12 teams/)).toBeTruthy()
    expect(panel.getByText(/Registration status.*STATUS/)).toBeTruthy()
    expect(panel.getByText(/Materials.*TRD/)).toBeTruthy()
    expect(panel.getByText(/K.*Entrance.*existing/i)).toBeTruthy()
    expect(panel.getByText(/L.*DISQUALIFICATION_REASON.*new/i)).toBeTruthy()
  }
  fireEvent.change(panel.getByLabelText('Column for Hall admission'), { target: { value: 'Other' } })
  expect(panel.queryByRole('link')).toBeNull()
  fireEvent.click(panel.getByRole('button', { name: 'Cancel' }))
  expect(panel.queryByRole('checkbox')).toBeNull()
  const request = [`${base}/event-export/preview`, 'csrf', { columns: {
    HALL_ADMITTED: 'Entrance', DISQUALIFICATION_REASON: 'DISQUALIFICATION_REASON',
  } }]
  expect(posts).toEqual([request, request])
})

test('preview identifies occupied cells, incompatible headers and overlaps with CHECK-IN', async () => {
  overview([{ code: 'occupied', target: 'K2' }, { code: 'invalid_header', target: 'Entrance' },
    { code: 'overlap', target: 'TRD' }, { code: 'merged', target: 'L' }])
  const panel = await chooseColumns()
  fireEvent.click(panel.getByRole('button', { name: 'Preview export' }))
  const alert = await panel.findByRole('alert')
  expect(alert.textContent).toMatch(/K2.*occupied/)
  expect(alert.textContent).toMatch(/Entrance.*header/)
  expect(alert.textContent).toMatch(/TRD.*already mapped/)
  expect(alert.textContent).toMatch(/L.*merged/)
})
