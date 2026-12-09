import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { BadgeCatalog } from './BadgeCatalog'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function response(value: unknown) {
  return { ok: true, status: 200, json: async () => value }
}

test('only adds a category and queues the spreadsheet dropdown update', async () => {
  const catalog = [{ id: 'existing-id', name: 'Guest', color_hex: '#FFB916', sort_order: 0 }]
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    if (url === '/api/admin/badges/sheet-id/categories/sync') return response({ pending: false, error: null })
    if (url === '/api/admin/badges/sheet-id/categories') {
      return response(options?.method === 'POST' ? JSON.parse(options.body as string) : catalog)
    }
    throw new Error(url)
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<BadgeCatalog csrfToken="csrf-value" sheetId="sheet-id" />)
  expect(await screen.findByText('Guest')).toBeTruthy()
  expect(screen.queryByDisplayValue('Guest')).toBeNull()
  expect(screen.queryByRole('button', { name: 'Remove category' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Add category' }))
  fireEvent.change(screen.getByLabelText('Category name'), { target: { value: 'Volunteer' } })
  fireEvent.change(screen.getByLabelText('Badge color'), { target: { value: '#123456' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save category' }))
  await screen.findByText('Updating the spreadsheet dropdown and colors…')
  const save = fetchMock.mock.calls.find(([url, options]) => url === '/api/admin/badges/sheet-id/categories' && options?.method === 'POST')!
  expect(save[1]?.headers).toMatchObject({ 'X-CSRF-Token': 'csrf-value' })
  expect(JSON.parse(save[1]?.body as string)[1]).toMatchObject({ name: 'Volunteer', color_hex: '#123456', sort_order: 1 })
  await waitFor(() => expect(fetchMock).toHaveBeenCalled())
})
