import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { BadgeLinks } from './BadgeLinks'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('links a contest to the shared BADGES sheet without reconfiguring Sheets', async () => {
  const first = { id: 'contest-a', name: 'Contest A', checkin_gid: 0, badge_sheet_id: 'badge-id', replacement_badge_category: 'Contestant' }
  const second = { id: 'contest-b', name: 'Contest B', checkin_gid: 0, badge_sheet_id: null, replacement_badge_category: null }
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    if (url === '/api/admin/contests') return { ok: true, json: async () => [first, second] }
    if (url === '/api/admin/badges/badge-id/categories') return { ok: true, json: async () => [{ name: 'Contestant' }, { name: 'Guest' }] }
    if (url === '/api/admin/badges/links') return { ok: true, json: async () => ({ ...second, badge_sheet_id: 'badge-id' }) }
    throw new Error(`${url} ${options?.method}`)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<BadgeLinks csrfToken="csrf-value" sheetId="badge-id" />)
  await screen.findByText('Contest A')
  expect(screen.queryByText('Contest B')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Add link' }))
  fireEvent.change(screen.getByLabelText('Contest name'), { target: { value: 'contest-b' } })
  fireEvent.change(screen.getByLabelText('Automatic replacement badge category'), { target: { value: 'Guest' } })
  fireEvent.click(screen.getByRole('button', { name: 'Link contest' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/badges/links', expect.objectContaining({
    method: 'POST', headers: expect.objectContaining({ 'X-CSRF-Token': 'csrf-value' }),
    body: JSON.stringify({ contest_id: 'contest-b', badge_sheet_id: 'badge-id', replacement_badge_category: 'Guest' }),
  })))
  expect(await screen.findByText('Contest B linked to Badges.')).toBeTruthy()
  expect(fetchMock.mock.calls.some(([url]) => url.includes('/preview') || url.includes('/apply'))).toBe(false)
})

test('shows why another link cannot be added and saves only changed replacement categories', async () => {
  let contest = { id: 'contest-a', name: 'Contest A', checkin_gid: 0, badge_sheet_id: 'badge-id', replacement_badge_category: 'Contestant' }
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    if (url === '/api/admin/contests') return { ok: true, json: async () => [contest] }
    if (url === '/api/admin/badges/badge-id/categories') return { ok: true, json: async () => [{ name: 'Contestant' }, { name: 'Guest' }] }
    if (url === '/api/admin/badges/links') {
      contest = { ...contest, replacement_badge_category: (JSON.parse(String(options?.body)) as { replacement_badge_category: string }).replacement_badge_category }
      return { ok: true, json: async () => contest }
    }
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<BadgeLinks csrfToken="csrf-value" sheetId="badge-id" />)
  await screen.findByText('Contest A')
  expect(screen.getByRole('button', { name: 'Add link' }).hasAttribute('disabled')).toBe(true)
  expect(screen.getByText('All contests are linked.')).toBeTruthy()

  fireEvent.click(screen.getByRole('button', { name: 'Edit' }))
  const save = screen.getByRole('button', { name: 'Save changes' })
  expect(save.hasAttribute('disabled')).toBe(true)
  expect(fetchMock.mock.calls.filter(([url]) => url === '/api/admin/badges/links')).toHaveLength(0)
  fireEvent.change(screen.getByLabelText('Automatic replacement badge category'), { target: { value: 'Guest' } })
  expect(save.hasAttribute('disabled')).toBe(false)
  fireEvent.click(save)
  expect(await screen.findByText('Replacement category updated for Contest A.')).toBeTruthy()
  expect(fetchMock.mock.calls.filter(([url]) => url === '/api/admin/badges/links')).toHaveLength(1)
})

test('shows the independent badge sheet state when there are no contests', async () => {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    if (url === '/api/admin/contests' || url === '/api/admin/badges/badge-id/categories') return { ok: true, json: async () => [] }
    throw new Error(url)
  }))
  render(<BadgeLinks csrfToken="csrf-value" sheetId="badge-id" />)
  expect(await screen.findByText('No contests linked to Badges.')).toBeTruthy()
  expect(screen.getByText('No contests yet. Badges can still be used separately.')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Add link' }).hasAttribute('disabled')).toBe(true)
})

test('cancelling link edits stays local and does not refresh the parent setup', async () => {
  const contest = { id: 'contest-a', name: 'Contest A', checkin_gid: 0, badge_sheet_id: 'badge-id', replacement_badge_category: 'Contestant' }
  const available = { id: 'contest-b', name: 'Contest B', checkin_gid: 0, badge_sheet_id: null, replacement_badge_category: null }
  const fetchMock = vi.fn(async (url: string) => {
    if (url === '/api/admin/contests') return { ok: true, json: async () => [contest, available] }
    if (url === '/api/admin/badges/badge-id/categories') return { ok: true, json: async () => [{ name: 'Contestant' }, { name: 'Guest' }] }
    throw new Error(url)
  })
  const onChanged = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  render(<BadgeLinks csrfToken="csrf-value" sheetId="badge-id" onChanged={onChanged} />)
  await screen.findByText('Contest A')
  const initialFetches = fetchMock.mock.calls.length

  fireEvent.click(screen.getByRole('button', { name: 'Edit' }))
  fireEvent.change(screen.getByLabelText('Automatic replacement badge category'), { target: { value: 'Guest' } })
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(screen.getByText('Contestant')).toBeTruthy()

  fireEvent.click(screen.getByRole('button', { name: 'Add link' }))
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(screen.queryByLabelText('Contest name')).toBeNull()
  expect(onChanged).not.toHaveBeenCalled()
  expect(fetchMock).toHaveBeenCalledTimes(initialFetches)
})
