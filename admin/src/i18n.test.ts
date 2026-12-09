import { describe, expect, it } from 'vitest'
import { t } from './i18n'

describe('English UI catalog', () => {
  it('inserts names and counts without changing protocol values', () => {
    expect(t('accountLabel', { name: 'Alex' })).toBe('Account: Alex')
    expect(t('previewRows', { count: 3 })).toBe('Preview: 3 rows')
    expect(t('previewOneRow')).toBe('Preview: 1 row')
    expect(t('createColumnsConfirm', { columns: 'STATUS, TRD' }))
      .toBe('Create these columns in the selected badge tab: STATUS, TRD?')
  })
})
