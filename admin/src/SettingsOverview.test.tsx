import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { SettingsOverview } from './SettingsOverview'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('shows only brief system setup and health, then marks stale data when the backend fails', async () => {
  let ready = true
  const fetchMock = vi.fn(async (url: string) => {
    if (url === '/health/ready') return { ok: ready }
    if (url === '/api/admin/dashboard?global_only=true') return { ok: true, json: async () => ({ contests: [
      { id: 'contest-a', name: 'Fictional Contest', checkin_bound: true, blocked: 0, unresolved_conflicts: 0 },
      { id: 'contest-b', name: 'Draft Contest', checkin_bound: false, blocked: 0, unresolved_conflicts: 0 },
    ] }) }
    if (url === '/api/admin/badges/overview') return { ok: true, json: async () => ({ sheet: { id: 'badge-sheet' }, blocked_deliveries: 0 }) }
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<SettingsOverview displayOffsetMinutes={180} />)
  const overview = await screen.findByRole('region', { name: 'Overview' })
  await within(overview).findByRole('link', { name: /Fictional Contest/ })
  expect(within(overview).getByText('Ready')).toBeTruthy()
  expect(within(overview).getByRole('link', { name: /Fictional Contest/ }).getAttribute('href')).toBe('#/contests/contest-a/overview')
  expect(within(overview).getByRole('link', { name: /Draft Contest/ }).textContent).toContain('Needs setup')
  expect(within(overview).getByRole('link', { name: /Badge system/ }).textContent).toContain('Spreadsheet connected')
  expect(within(overview).queryByText(/Pending:|Sending:|Blocked:/)).toBeNull()

  ready = false
  fireEvent.click(within(overview).getByRole('button', { name: 'Refresh' }))
  await waitFor(() => expect(within(overview).getByText('Unavailable')).toBeTruthy())
  expect(within(overview).getByRole('alert').textContent).toContain('last available data')
  expect(within(overview).getByRole('link', { name: /Fictional Contest/ })).toBeTruthy()
})
