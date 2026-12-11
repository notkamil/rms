import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { App } from './App'

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  window.history.replaceState(null, '', '/')
})

const contest = '00000000-0000-4000-8000-000000000001'
const base = `/api/admin/contests/${contest}`

function overview(problems: object[] = [], stale = false, recovery?: (url: string, options?: RequestInit) => Response) {
  const posts: unknown[] = []
  vi.stubGlobal('fetch', async (url: string, options?: RequestInit) => {
    if (recovery && url.startsWith(`${base}/event-export`)) return recovery(url, options)
    if (url === `${base}/event-export`) return Response.json({ columns: null })
    if (options?.method === 'POST') {
      posts.push([url, new Headers(options.headers).get('X-CSRF-Token'), JSON.parse(String(options.body))])
      if (url === `${base}/event-export/apply`) return stale ? new Response(null, { status: 409 })
        : Response.json({ columns: JSON.parse(String(options.body)).columns })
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
  expect(panel.queryByRole('button', { name: 'Enable event export' })).toBeNull()
})


test('approval sends only the reviewed mapping and digest, then displays enabled status', async () => {
  const posts = overview()
  const panel = await chooseColumns()
  fireEvent.click(panel.getByRole('button', { name: 'Preview export' }))
  const button = await panel.findByRole('button', { name: 'Enable event export' })
  vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true)
  fireEvent.click(button)
  expect(posts).toHaveLength(1)
  fireEvent.click(button)
  expect(await panel.findByText(/Event export is enabled/)).toBeTruthy()
  expect(posts[1]).toEqual([`${base}/event-export/apply`, 'csrf', { digest: 'hash',
    columns: { HALL_ADMITTED: 'Entrance', DISQUALIFICATION_REASON: 'DISQUALIFICATION_REASON' } }])
})

test('a changed sheet invalidates approval and prompts a fresh preview', async () => {
  overview([], true)
  const panel = await chooseColumns()
  fireEvent.click(panel.getByRole('button', { name: 'Preview export' }))
  vi.spyOn(window, 'confirm').mockReturnValue(true)
  fireEvent.click(await panel.findByRole('button', { name: 'Enable event export' }))
  expect((await panel.findByRole('alert')).textContent).toMatch(/changed.*preview/i)
  expect(panel.queryByRole('button', { name: 'Enable event export' })).toBeNull()
})

test('paused teams show the observed edit and live decision, require approval again on drift and allow retry', async () => {
  const id = '00000000-0000-4000-8000-000000000007'
  const calls: unknown[] = []
  overview([], false, (url, options) => {
    if (options?.method === 'POST') {
      calls.push([url, new Headers(options.headers).get('X-CSRF-Token'), JSON.parse(String(options.body))])
      return new Response(null, { status: calls.length === 1 ? 409 : calls.length === 2 ? 502 : 200 })
    }
    return Response.json({
      columns: { DISQUALIFIED: 'Ban', DISQUALIFICATION_REASON: 'Reason' }, pending: 3, blocked: false,
      paused: calls.length === 3 ? [] : [{
        team_id: id, number: '007', name: 'Northwind', digest: calls.length ? 'second' : 'first',
        confirmed: { DISQUALIFIED: { boolValue: false }, DISQUALIFICATION_REASON: null },
        observed: { DISQUALIFIED: { boolValue: true }, DISQUALIFICATION_REASON: { stringValue: calls.length ? 'updated note' : 'note' } },
        desired: { DISQUALIFIED: { boolValue: true }, DISQUALIFICATION_REASON: { stringValue: 'Decision in RMS' } },
      }],
    })
  })
  const confirm = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValue(true)
  const panel = within(await screen.findByRole('region', { name: 'Event export' }))
  const link = await panel.findByRole('link', { name: /007.*Northwind/ })
  expect(link.getAttribute('href')).toBe(`#/contests/${contest}/teams/${id}`)
  expect(panel.getByText(/3 pending.*1 paused/)).toBeTruthy()
  expect(panel.getByText(/changed or could not be verified/)).toBeTruthy()
  expect(panel.getByText('Last confirmed')).toBeTruthy()
  expect(panel.getByText('Observed in Sheets')).toBeTruthy()
  expect(panel.getByText('Current RMS values')).toBeTruthy()
  expect(panel.getByText('"note"')).toBeTruthy()
  expect(panel.getByText('"Decision in RMS"')).toBeTruthy()
  const restore = () => fireEvent.click(panel.getByRole('button', { name: /Restore.*007/ }))
  restore()
  expect(calls).toEqual([])
  restore()
  expect(confirm.mock.calls[1][0]).toMatch(/007.*current RMS/i)
  expect(await panel.findByText('"updated note"')).toBeTruthy()
  expect((await panel.findByRole('alert')).textContent).toMatch(/changed.*review/i)
  restore()
  expect(await panel.findByText(/Could not verify.*try again/)).toBeTruthy()
  expect(panel.getByText('"updated note"')).toBeTruthy()
  restore()
  expect(await panel.findByText(/3 pending.*0 paused/)).toBeTruthy()
  expect(panel.queryByRole('button', { name: /Restore.*007/ })).toBeNull()
  expect(calls).toEqual(['first', 'second', 'second'].map((digest) => [
    `${base}/event-export/${id}/restore`, 'csrf', { confirmed: true, digest },
  ]))
})

test('a changed CHECK-IN binding blocks recovery and a refresh shows the latest pending count', async () => {
  let blocked = true
  overview([], false, () => Response.json({
    columns: { DISQUALIFIED: 'Ban' }, blocked, pending: blocked ? 1 : 0, paused: [],
  }))
  const panel = within(await screen.findByRole('region', { name: 'Event export' }))
  expect(await panel.findByText(/Check the CHECK-IN binding/)).toBeTruthy()
  blocked = false
  fireEvent.click(panel.getByRole('button', { name: 'Refresh delivery status' }))
  expect(await panel.findByText(/0 pending.*0 paused/)).toBeTruthy()
  expect(panel.queryByText(/Check the CHECK-IN binding/)).toBeNull()
})

test('review preserves exact text and distinguishes it from booleans, numbers and formulas', async () => {
  overview([], false, () => Response.json({
    columns: { DISQUALIFIED: 'Ban', HALL_ADMITTED_BY: 'Who', DISQUALIFICATION_REASON: 'Reason' },
    pending: 0, blocked: false,
    paused: [{
      team_id: '00000000-0000-4000-8000-000000000007', number: '007', name: 'Northwind', digest: 'observed',
      confirmed: {
        DISQUALIFIED: { boolValue: true }, HALL_ADMITTED_BY: { stringValue: '1' },
        DISQUALIFICATION_REASON: { stringValue: '  quoted "note"  ' },
      },
      observed: {
        DISQUALIFIED: { stringValue: 'TRUE' }, HALL_ADMITTED_BY: { numberValue: 1 },
        DISQUALIFICATION_REASON: { formulaValue: '=HYPERLINK("https://example.test")' },
      },
      desired: {
        DISQUALIFIED: { boolValue: false }, HALL_ADMITTED_BY: null,
        DISQUALIFICATION_REASON: { stringValue: '=HYPERLINK("https://example.test")' },
      },
    }],
  }))
  const table = within(await screen.findByRole('table'))
  expect(table.getAllByRole('cell').map((cell) => cell.textContent)).toEqual([
    'TRUE', '"TRUE"', 'FALSE', '"1"', '1', 'Empty',
    String.raw`"  quoted \"note\"  "`, 'Formula =HYPERLINK("https://example.test")',
    String.raw`"=HYPERLINK(\"https://example.test\")"`,
  ])
  expect(table.queryByRole('link')).toBeNull()
})
