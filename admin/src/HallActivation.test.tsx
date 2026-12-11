import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { App } from './App'

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  window.history.replaceState(null, '', '/')
})

test('confirms irreversible hall admission for the selected contest and restores its status on reload', async () => {
  const first = '00000000-0000-4000-8000-000000000001'
  const second = '00000000-0000-4000-8000-000000000002'
  const statusPath = (id: string) => `/api/admin/contests/${id}/hall-admission`
  const overviewPath = (id: string) => `/#/contests/${id}/overview`
  const contests = [{ id: first, name: 'Contest A' }, { id: second, name: 'Contest B' }]
    .map((contest) => ({ ...contest, badge_sheet_id: null, replacement_badge_category: null, materials: [] }))
  const enabled = new Set<string>()
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    if (url === '/api/admin/session') {
      return Response.json({
        admin: { id: 'admin', username: 'operator', is_superadmin: false, disabled: false },
        csrf_token: 'csrf',
      })
    }
    if (url === '/api/admin/initial-setup') return Response.json({ needs_setup: false })
    if (url === '/api/admin/accounts') return Response.json([])
    if (url === '/api/admin/contests') return Response.json(contests)
    if (url.startsWith('/api/admin/dashboard')) {
      return Response.json({
        contests: [], queue: [], badge_queue: [], unresolved_conflicts: [], audit: [], registrars: [],
        integration: { checkin_credentials_configured: false, checkin_last_successful_delivery_ms: null, badges_delivery_available: false },
      })
    }
    for (const { id } of contests) {
      if (url === statusPath(id)) return Response.json({ hall_admission_enabled: enabled.has(id) })
      if (url === `${statusPath(id)}/activate` && options?.method === 'POST'
        && new Headers(options.headers).get('X-CSRF-Token') === 'csrf') {
        enabled.add(id)
        return Response.json({ hall_admission_enabled: true })
      }
    }
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  const confirm = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true)
  window.history.replaceState(null, '', overviewPath(first))
  const page = render(<App />)

  const enable = await screen.findByRole('button', { name: 'Enable hall admission' })
  fireEvent.click(enable)
  expect(confirm.mock.calls[0]?.[0]).toMatch(/Contest A.*cannot be undone/i)
  expect(fetchMock).not.toHaveBeenCalledWith(`${statusPath(first)}/activate`, expect.anything())
  expect(screen.getByText('Hall admission is off.')).toBeTruthy()

  fireEvent.click(enable)
  const panel = await screen.findByRole('region', { name: 'Hall admission' })
  expect(await within(panel).findByText('Hall admission is enabled.')).toBeTruthy()
  expect(within(panel).queryByRole('button')).toBeNull()
  page.unmount()
  const reloaded = render(<App />)
  expect(await screen.findByText('Hall admission is enabled.')).toBeTruthy()
  reloaded.unmount()

  window.history.replaceState(null, '', overviewPath(second))
  render(<App />)
  expect(await screen.findByText('Hall admission is off.')).toBeTruthy()
})
