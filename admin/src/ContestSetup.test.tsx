import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { ContestSetup } from './ContestSetup'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function response(value: unknown, status = 200) {
  return { ok: status < 400, status, json: async () => value }
}

const headers = ['Number', 'Univ', 'Team', 'Con1', 'Con2', 'Con3', 'Comment']

test('previews the initial source and creates a separate working tab with the CSRF token', async () => {
  const preview = { digest: 'digest-1', row_count: 1, examples: [['007', 'Northbridge', 'Lights']],
    missing_columns: ['STATUS', 'REG_COMMENT', 'TRD', 'Dict'], problems: [], already_imported: false, configuration_changed: false }
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    void options
    if (url === '/api/admin/contests') return response([])
    if (url.includes('/tabs?')) return response([{ gid: 0, title: 'Sheet1', column_count: 26 }])
    if (url.includes('/sample?')) return response({ sheet: { gid: 0, title: 'Sheet1', column_count: 26 }, headers, rows: [['007', 'Northbridge', 'Lights']] })
    if (url.endsWith('/preview')) return response(preview)
    if (url.endsWith('/apply')) return response({ contest_id: 'id' })
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('confirm', vi.fn().mockReturnValue(true))
  render(<ContestSetup csrfToken="csrf-value" />)
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/contests'))
  fireEvent.change(screen.getByLabelText('Contest name'), { target: { value: 'Test contest' } })
  fireEvent.change(screen.getByLabelText('Check-in spreadsheet URL'), { target: { value: 'https://docs.google.com/spreadsheets/d/TEST_ID/edit' } })
  fireEvent.click(screen.getByRole('button', { name: 'Load spreadsheet tabs' }))
  await screen.findByText('Sample from Sheet1')
  fireEvent.change(screen.getByLabelText('Materials (comma separated)'), { target: { value: 'TRD, Dict' } })
  fireEvent.click(screen.getByRole('button', { name: 'Preview team import' }))
  await screen.findByText('Preview: 1 row')
  expect(fetchMock.mock.calls.some(([url]) => url.endsWith('/apply'))).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Confirm and save' }))
  await waitFor(() => expect(fetchMock.mock.calls.some(([url]) => url.endsWith('/apply'))).toBe(true))
  const applyCall = fetchMock.mock.calls.find(([url]) => url.endsWith('/apply')) as unknown as [string, RequestInit]
  const request = applyCall[1]
  expect(request.headers).toMatchObject({ 'X-CSRF-Token': 'csrf-value' })
  expect(JSON.parse(request.body as string)).toMatchObject({ digest: 'digest-1', confirm_create_columns: false, confirm_reconfiguration: false,
    config: { contest_name: 'Test contest', source_sheet_gid: 0, existing_target_gid: null, new_target_title: 'check-in',
      columns: { number: 'Number', material_columns: ['TRD', 'Dict'], last_updated: 'Last updated', by_whom: 'By whom' } } })
  expect(window.confirm).not.toHaveBeenCalled()
})

test('blocks apply when preview reports an invalid team number', async () => {
  const preview = { digest: 'bad', row_count: 0, examples: [], missing_columns: [],
    problems: ['Row 2: Number must be exactly three ASCII digits; got "7"'], already_imported: false, configuration_changed: false }
  const fetchMock = vi.fn(async (url: string) => {
    if (url === '/api/admin/contests') return response([])
    if (url.includes('/tabs?')) return response([{ gid: 0, title: 'Sheet1', column_count: 26 }])
    if (url.includes('/sample?')) return response({ sheet: { gid: 0, title: 'Sheet1', column_count: 26 }, headers, rows: [['7', 'Uni', 'Team']] })
    if (url.endsWith('/preview')) return response(preview)
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<ContestSetup csrfToken="csrf" />)
  fireEvent.change(await screen.findByLabelText('Contest name'), { target: { value: 'Test contest' } })
  fireEvent.change(screen.getByLabelText('Check-in spreadsheet URL'), { target: { value: 'https://docs.google.com/spreadsheets/d/TEST_ID/edit' } })
  fireEvent.click(screen.getByRole('button', { name: 'Load spreadsheet tabs' }))
  await screen.findByText('Sample from Sheet1')
  fireEvent.click(screen.getByRole('button', { name: 'Preview team import' }))
  await screen.findByText(/exactly three ASCII digits/)
  expect(screen.queryByRole('button', { name: 'Confirm and save' })).toBeNull()
  expect(fetchMock.mock.calls.some(([url]) => url.endsWith('/apply'))).toBe(false)
})

test('shared BADGES connection page contains no CHECK-IN editing form', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => response([])))
  render(<ContestSetup csrfToken="csrf" scope="badges" />)
  expect(await screen.findByLabelText('Badge spreadsheet URL')).toBeTruthy()
  expect(screen.queryByLabelText('Check-in spreadsheet URL')).toBeNull()
  expect(screen.queryByLabelText('Contest')).toBeNull()
})

test('connects shared BADGES before any contest exists', async () => {
  const badgeHeaders = ['Request ID', 'Category', 'Number', 'Name', 'Surname', 'Univ', 'Team', 'Status', 'Source', 'Created by', 'Contest', 'Last updated', 'By whom']
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    void options
    if (url === '/api/admin/contests') return response([])
    if (url.includes('/tabs?')) return response([{ gid: 0, title: 'queue', column_count: 26 }])
    if (url.includes('/sample?')) return response({ sheet: { gid: 0, title: 'queue', column_count: 26 }, headers: [], rows: [] })
    if (url === '/api/admin/badges/connection/preview') return response({ digest: 'empty-badge-sheet', row_count: 0, examples: [], missing_columns: badgeHeaders, problems: [], already_imported: false, configuration_changed: false })
    if (url === '/api/admin/badges/connection/apply') return response('badge-id')
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<ContestSetup csrfToken="csrf" scope="badges" />)
  fireEvent.change(await screen.findByLabelText('Badge spreadsheet URL'), { target: { value: 'https://docs.google.com/spreadsheets/d/BADGES/edit' } })
  fireEvent.click(screen.getByRole('button', { name: 'Load spreadsheet tabs' }))
  await screen.findByText('Sample from queue')
  fireEvent.click(screen.getByRole('button', { name: 'Preview connection' }))
  await screen.findByText('Preview: 0 rows')
  expect(screen.getByText('This badge tab is empty. Confirm and save will create the columns, dropdowns, and colors automatically.')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Confirm and save' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/badges/connection/apply', expect.objectContaining({ method: 'POST' })))
  const applyCall = fetchMock.mock.calls.find(([url]) => url === '/api/admin/badges/connection/apply')!
  const body = JSON.parse(applyCall[1]?.body as string)
  expect(body.config).toMatchObject({ sheet_gid: 0, categories: expect.arrayContaining([expect.objectContaining({ name: 'Contestant' })]) })
  expect(body.config.contest_id).toBeUndefined()
  expect(body.confirm_create_columns).toBe(true)
})

test('links a BADGES category through the admin flow without material editing', async () => {
  const contest = { id: 'contest-id', name: 'Fictional contest', checkin_url: 'https://docs.google.com/spreadsheets/d/CHECKIN/edit',
    checkin_gid: 0, checkin_mapping: null, badge_url: null, badge_gid: null, badge_mapping: null,
    replacement_badge_category: null, materials: ['TRD'] }
  const badgeHeaders = ['Request ID', 'Category', 'Number', 'Name', 'Surname', 'Univ', 'Team', 'Status', 'Source', 'Created by', 'Contest']
  const preview = { digest: 'badges-digest', row_count: 1, examples: [['request-id', 'Guest', '']],
    missing_columns: [], problems: [], already_imported: false, configuration_changed: false }
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    void options
    if (url === '/api/admin/contests') return response([contest])
    if (url.includes('/tabs?')) return response([{ gid: 0, title: 'Sheet1', column_count: 26 }])
    if (url.includes('/sample?')) return response({ sheet: { gid: 0, title: 'Sheet1', column_count: 26 }, headers: badgeHeaders, rows: [] })
    if (url.endsWith('/preview')) return response(preview)
    if (url.endsWith('/apply')) return response(contest)
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<ContestSetup csrfToken="csrf-value" />)
  await screen.findByRole('option', { name: 'Fictional contest' })
  fireEvent.change(screen.getByLabelText('Contest'), { target: { value: 'contest-id' } })
  expect(screen.queryByRole('button', { name: 'Save materials' })).toBeNull()

  fireEvent.change(screen.getByLabelText('Badge spreadsheet URL'), { target: { value: 'https://docs.google.com/spreadsheets/d/BADGES/edit' } })
  fireEvent.click(screen.getByRole('button', { name: 'Load spreadsheet tabs' }))
  await screen.findByText('Sample from Sheet1')
  fireEvent.change(screen.getByLabelText('Automatic replacement badge category'), { target: { value: 'Contestant' } })
  fireEvent.click(screen.getByRole('button', { name: 'Preview connection' }))
  await screen.findByText('Preview: 1 row')
  fireEvent.click(screen.getByRole('button', { name: 'Confirm and save' }))
  await waitFor(() => expect(fetchMock.mock.calls.some(([url]) => url.endsWith('/badges/apply'))).toBe(true))
  const applyCall = fetchMock.mock.calls.find(([url]) => url.endsWith('/badges/apply'))!
  expect(JSON.parse(applyCall[1]?.body as string)).toMatchObject({ digest: 'badges-digest', confirm_create_columns: false,
    config: { contest_id: 'contest-id', replacement_badge_category: 'Contestant', columns: { status: 'Status' } } })
})
