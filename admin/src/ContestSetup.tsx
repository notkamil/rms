import { useEffect, useState, type FormEvent } from 'react'
import { t, type MessageKey } from './i18n'

type Mapping = {
  number: string; univ: string; team: string; con1: string; con2: string; con3: string
  organizer_comment: string | null; registration_status: string; registration_comment: string
  last_updated: string | null; by_whom: string | null
  material_columns: string[]
}
type BadgeMapping = {
  request_id: string; category: string; number: string; name: string; surname: string
  univ: string; team: string; status: string
  source: string; created_by: string; contest: string
  last_updated: string; by_whom: string
}
type Contest = {
  id: string; name: string; badge_sheet_id: string | null; checkin_url: string | null; checkin_gid: number | null; checkin_source_gid: number | null
  checkin_mapping: Mapping | null; badge_url: string | null; badge_gid: number | null
  badge_mapping: BadgeMapping | null; replacement_badge_category: string | null
}
type Tab = { gid: number; title: string; column_count: number }
type Sample = { sheet: Tab; headers: string[]; rows: string[][] }
type Preview = { digest: string; row_count: number; examples: string[][]; missing_columns: string[]; problems: string[]; already_imported: boolean; configuration_changed: boolean }

const defaultCategories = ['Contestant', 'Contestant school', 'Judge', 'Judge school', 'Staff', 'Coach', 'Guest']
const initialCategoryValues = [
  ['Contestant', '#B72D20'], ['Contestant school', '#F4AAF5'], ['Judge', '#5085C5'],
  ['Judge school', '#810087'], ['Staff', '#3DBB6B'], ['Coach', '#FFB916'], ['Guest', '#FFB916'],
] as const
const checkinDefaults: Mapping = { number: 'Number', univ: 'Univ', team: 'Team', con1: 'Con1', con2: 'Con2', con3: 'Con3', organizer_comment: 'Comment', registration_status: 'STATUS', registration_comment: 'REG_COMMENT', last_updated: 'Last updated', by_whom: 'By whom', material_columns: [] }
const badgeDefaults: BadgeMapping = { request_id: 'Request ID', category: 'Category', number: 'Number', name: 'Name', surname: 'Surname', univ: 'Univ', team: 'Team', status: 'Status', source: 'Source', created_by: 'Created by', contest: 'Contest', last_updated: 'Last updated', by_whom: 'By whom' }
const sourceFields = ['number', 'univ', 'team', 'con1', 'con2', 'con3', 'organizer_comment'] as const
const badgeFields = Object.keys(badgeDefaults) as Array<keyof BadgeMapping>
const fieldLabels: Record<Exclude<keyof Mapping, 'material_columns'> | keyof BadgeMapping, MessageKey> = {
  number: 'fieldNumber', univ: 'fieldUniv', team: 'fieldTeam', con1: 'fieldCon1',
  con2: 'fieldCon2', con3: 'fieldCon3', organizer_comment: 'fieldOrganizerComment',
  registration_status: 'fieldRegistrationStatus', registration_comment: 'fieldRegistrationComment',
  request_id: 'fieldRequestId', category: 'fieldCategory', name: 'fieldName',
  surname: 'fieldSurname', status: 'fieldStatus', source: 'fieldSource', created_by: 'fieldCreatedBy', contest: 'fieldContest',
  last_updated: 'fieldLastUpdated', by_whom: 'fieldByWhom',
}

async function data<T>(response: Response): Promise<T> {
  if (!response.ok) {
    let message = `HTTP ${response.status}`
    try { message = (await response.json() as { error: string }).error || message } catch { /* status remains */ }
    throw new Error(message)
  }
  return response.json() as Promise<T>
}

export function ContestSetup({ csrfToken, scope = 'all', onCreated, onUpdated }: {
  csrfToken: string; scope?: 'all' | 'create' | 'badges'; onCreated?: (id: string) => void; onUpdated?: () => void
}) {
  const [contests, setContests] = useState<Contest[]>([])
  const [selected, setSelected] = useState('new')
  const [newId, setNewId] = useState(() => crypto.randomUUID())
  const [name, setName] = useState('')
  const [checkinUrl, setCheckinUrl] = useState('')
  const [checkinGid, setCheckinGid] = useState<number | null>(null)
  const [targetMode, setTargetMode] = useState<'new' | 'existing'>('new')
  const [targetGid, setTargetGid] = useState<number | null>(null)
  const [targetTitle, setTargetTitle] = useState('check-in')
  const [confirmReplaceTarget, setConfirmReplaceTarget] = useState(false)
  const [checkinTabs, setCheckinTabs] = useState<Tab[]>([])
  const [checkinSample, setCheckinSample] = useState<Sample | null>(null)
  const [mapping, setMapping] = useState<Mapping>(checkinDefaults)
  const [materialText, setMaterialText] = useState('')
  const [checkinPreview, setCheckinPreview] = useState<Preview | null>(null)
  const [badgesUrl, setBadgesUrl] = useState('')
  const [badgesGid, setBadgesGid] = useState<number | null>(null)
  const [badgeTabs, setBadgeTabs] = useState<Tab[]>([])
  const [badgeSample, setBadgeSample] = useState<Sample | null>(null)
  const [badgeMapping, setBadgeMapping] = useState<BadgeMapping>(badgeDefaults)
  const [category, setCategory] = useState('')
  const [categoryNames, setCategoryNames] = useState(defaultCategories)
  const [initialCategories, setInitialCategories] = useState(() => initialCategoryValues.map(([categoryName, color_hex], sort_order) => ({
    id: crypto.randomUUID(), name: categoryName as string, color_hex: color_hex as string, sort_order,
  })))
  const [formTouched, setFormTouched] = useState(false)
  const [badgesPreview, setBadgesPreview] = useState<Preview | null>(null)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')

  async function refresh() {
    const items = await data<Contest[]>(await fetch('/api/admin/contests'))
    setContests(items)
    return items
  }
  useEffect(() => { void refresh().catch(() => setError(t('loadContestsFailed'))) }, [])

  function choose(id: string) {
    setSelected(id); setCheckinPreview(null); setBadgesPreview(null); setError(''); setMessage('')
    const contest = contests.find((item) => item.id === id)
    setName(contest?.name ?? '')
    setCheckinUrl(contest?.checkin_url ?? ''); setCheckinGid(contest?.checkin_source_gid ?? null)
    setTargetGid(null); setTargetMode('new'); setTargetTitle('check-in'); setConfirmReplaceTarget(false)
    setCheckinTabs([]); setCheckinSample(null); setMapping(contest?.checkin_mapping ?? checkinDefaults)
    setMaterialText((contest?.checkin_mapping?.material_columns ?? checkinDefaults.material_columns).join(', '))
    setBadgesUrl(contest?.badge_url ?? ''); setBadgesGid(contest?.badge_gid ?? null)
    setBadgeTabs([]); setBadgeSample(null); setBadgeMapping({ ...badgeDefaults, ...contest?.badge_mapping,
      last_updated: contest?.badge_mapping?.last_updated ?? badgeDefaults.last_updated,
      by_whom: contest?.badge_mapping?.by_whom ?? badgeDefaults.by_whom })
    setCategory(contest?.replacement_badge_category ?? '')
    setCategoryNames(defaultCategories)
    if (contest?.badge_sheet_id) {
      void fetch(`/api/admin/badges/${contest.badge_sheet_id}/categories`)
        .then((response) => data<Array<{ name: string }>>(response))
        .then((items) => setCategoryNames(items.map((item) => item.name)))
        .catch(() => setError(t('badgeCatalogLoadFailed')))
    }
  }

  const contestId = selected === 'new' ? newId : selected
  const checkinConfig = () => ({ contest_id: contestId, contest_name: name.trim(), spreadsheet_url: checkinUrl.trim(), source_sheet_gid: checkinGid,
    existing_target_gid: targetMode === 'existing' ? targetGid : null, new_target_title: targetMode === 'new' ? targetTitle.trim() : null,
    columns: { ...mapping, organizer_comment: mapping.organizer_comment || null,
      material_columns: materialText.split(',').map((s) => s.trim()).filter(Boolean) } })
  const badgeConfig = () => ({ contest_id: contestId, spreadsheet_url: badgesUrl.trim(), sheet_gid: badgesGid,
    columns: badgeMapping, replacement_badge_category: category || null })
  const badgeSystemConfig = () => ({ spreadsheet_url: badgesUrl.trim(), sheet_gid: badgesGid,
    columns: badgeMapping, categories: initialCategories.map((entry, sort_order) => ({ ...entry, sort_order })) })
  async function post<T>(path: string, body: object) {
    return data<T>(await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken }, body: JSON.stringify(body) }))
  }
  async function discover(kind: 'checkin' | 'badges') {
    setError(''); setMessage('')
    try {
      const url = kind === 'checkin' ? checkinUrl : badgesUrl
      const tabs = await data<Tab[]>(await fetch(`/api/admin/sheets/${kind}/tabs?url=${encodeURIComponent(url)}`))
      if (kind === 'checkin') { setCheckinTabs(tabs); setCheckinSample(null); setCheckinPreview(null) }
      else { setBadgeTabs(tabs); setBadgeSample(null); setBadgesPreview(null) }
      if (tabs.length === 1) await loadSample(kind, url, tabs[0].gid)
    } catch (e) { setError(String(e)) }
  }
  async function loadSample(kind: 'checkin' | 'badges', url: string, gid: number) {
    try {
      const sample = await data<Sample>(await fetch(`/api/admin/sheets/${kind}/sample?url=${encodeURIComponent(url)}&gid=${gid}`))
      if (kind === 'checkin') { setCheckinGid(gid); setCheckinSample(sample); setCheckinPreview(null) }
      else { setBadgesGid(gid); setBadgeSample(sample); setBadgesPreview(null) }
    } catch (e) { setError(String(e)) }
  }
  async function preview(kind: 'checkin' | 'badges', event: FormEvent) {
    event.preventDefault(); setError(''); setMessage('')
    try {
      if (kind === 'checkin') setCheckinPreview(await post<Preview>('/api/admin/contests/checkin/preview', checkinConfig()))
      else setBadgesPreview(await post<Preview>(scope === 'badges' ? '/api/admin/badges/connection/preview' : '/api/admin/contests/badges/preview',
        scope === 'badges' ? badgeSystemConfig() : badgeConfig()))
    } catch (e) { setError(String(e)) }
  }
  const blankBadgeTab = scope === 'badges' && badgeSample != null
    && badgeSample.headers.every((value) => !value.trim())
    && badgeSample.rows.every((row) => row.every((value) => !value.trim()))
  async function apply(kind: 'checkin' | 'badges', result: Preview) {
    if (kind === 'badges' && result.missing_columns.length && !(blankBadgeTab && result.row_count === 0 && result.problems.length === 0)
      && !window.confirm(t('createColumnsConfirm', { columns: result.missing_columns.join(', ') }))) return
    if (result.configuration_changed && !window.confirm(t('changeConfigurationConfirm', { kind: t(kind === 'checkin' ? 'checkinName' : 'badgeName') }))) return
    setError(''); setMessage('')
    try {
      if (kind === 'checkin') {
        await post('/api/admin/contests/checkin/apply', { config: checkinConfig(), digest: result.digest, confirm_create_columns: false, confirm_reconfiguration: false, confirm_replace_target: confirmReplaceTarget })
        await refresh(); setSelected(contestId)
        setCheckinPreview(null); setMessage(t('checkinSaved')); setFormTouched(false)
        onUpdated?.()
        if (selected === 'new') { setNewId(crypto.randomUUID()); onCreated?.(contestId) }
      } else {
        await post(scope === 'badges' ? '/api/admin/badges/connection/apply' : '/api/admin/contests/badges/apply', {
          config: scope === 'badges' ? badgeSystemConfig() : badgeConfig(), digest: result.digest,
          confirm_create_columns: result.missing_columns.length > 0, confirm_reconfiguration: result.configuration_changed,
        })
        await refresh(); setBadgesPreview(null); setMessage(t('badgesSaved')); setFormTouched(false); onUpdated?.()
      }
    } catch (e) { setError(String(e)) }
  }
  const current = contests.find((item) => item.id === contestId)
  return <section className="contest-setup" onChangeCapture={(event) => {
    if (event.target instanceof Element && event.target.closest('form')) setFormTouched(true)
  }}>
    {(scope === 'create' || scope === 'all') && <h2>{scope === 'create' ? t('createContestTitle') : t('contestsAndSheets')}</h2>}
    {error && <p role="alert" className="error">{error}</p>}
    {message && <p role="status">{message}</p>}
    {scope === 'all' && <label>{t('contest')}<select aria-label={t('contest')} value={selected} onChange={(e) => {
      if (formTouched && !window.confirm(t('discardUnsavedChanges'))) return
      setFormTouched(false); choose(e.target.value)
    }}>
      {scope === 'all' ? <option value="new">{t('newContest')}</option> : <option value="new">{t('selectContestToLink')}</option>}{contests.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
    </select></label>}
    {(scope === 'all' || scope === 'create') && !current && <form onSubmit={(e) => void preview('checkin', e)}>
      <h3>{t('checkinAndTeams')}</h3>
      <label>{t('contestName')}<input value={name} required onChange={(e) => { setName(e.target.value); setCheckinPreview(null) }} /></label>
      <label>{t('testCheckinUrl')}<input type="url" value={checkinUrl} required onChange={(e) => { setCheckinUrl(e.target.value); setCheckinTabs([]); setCheckinSample(null); setCheckinGid(null); setCheckinPreview(null) }} /></label>
      <button type="button" onClick={() => void discover('checkin')}>{t('loadCheckinSheets')}</button>
      {checkinTabs.length > 0 && <label>{t('sourceSheet')}<select value={checkinGid ?? ''} onChange={(e) => void loadSample('checkin', checkinUrl, Number(e.target.value))}>
        <option value="" disabled>{t('selectSheet')}</option>{checkinTabs.map((tab) => <option key={tab.gid} value={tab.gid}>{t('sheetGid', { name: tab.title, gid: tab.gid })}</option>)}
      </select></label>}
      {checkinSample && <><SampleTable sample={checkinSample} />
        <label>{t('targetSheetMode')}<select value={targetMode} onChange={(e) => { setTargetMode(e.target.value as 'new' | 'existing'); setCheckinPreview(null) }}>
          <option value="new">{t('createTargetSheet')}</option><option value="existing">{t('replaceTargetSheet')}</option>
        </select></label>
        {targetMode === 'new' ? <label>{t('targetSheetName')}<input required value={targetTitle} onChange={(e) => { setTargetTitle(e.target.value); setCheckinPreview(null) }} /></label>
          : <><label>{t('targetSheet')}<select required value={targetGid ?? ''} onChange={(e) => { setTargetGid(Number(e.target.value)); setConfirmReplaceTarget(false); setCheckinPreview(null) }}>
            <option value="" disabled>{t('selectSheet')}</option>{checkinTabs.filter((tab) => tab.gid !== checkinGid).map((tab) => <option key={tab.gid} value={tab.gid}>{t('sheetGid', { name: tab.title, gid: tab.gid })}</option>)}
          </select></label><label><input type="checkbox" checked={confirmReplaceTarget} onChange={(e) => setConfirmReplaceTarget(e.target.checked)} />{t('confirmReplaceTarget')}</label></>}
        <h4>{t('sourceColumnMapping')}</h4>{sourceFields.map((field) => <label key={field}>{t(fieldLabels[field])}<select value={mapping[field] ?? ''} onChange={(e) => { setMapping({ ...mapping, [field]: e.target.value || null }); setCheckinPreview(null) }}>
          <option value="">{field === 'organizer_comment' ? t('noOrganizerCommentColumn') : t('selectColumn')}</option>
          {checkinSample.headers.filter(Boolean).map((h, i) => <option key={`${h}-${i}`} value={h}>{h}</option>)}
        </select></label>)}
        <h4>{t('resultColumns')}</h4>
        {(['registration_status', 'registration_comment', 'last_updated', 'by_whom'] as const).map((field) => <label key={field}>{t(fieldLabels[field])}<input value={mapping[field] ?? ''} required onChange={(e) => { setMapping({ ...mapping, [field]: e.target.value }); setCheckinPreview(null) }} /></label>)}
        <label>{t('materialResultColumns')}<input value={materialText} placeholder="TRD, Dict, Mascot, Keyboard" aria-describedby="material-names-hint" onChange={(e) => { setMaterialText(e.target.value); setCheckinPreview(null) }} /></label>
        <small id="material-names-hint">{t('materialNamesHint')}</small>
        <button type="submit">{t('previewCheckinImport')}</button></>}
    </form>}
    {(scope === 'all' || scope === 'create') && checkinPreview && <PreviewPanel preview={checkinPreview} exampleLabels={t('checkinExampleLabels')} apply={() => void apply('checkin', checkinPreview)} disabled={targetMode === 'existing' && !confirmReplaceTarget} />}
    {(scope === 'badges' || (scope === 'all' && current)) && <form onSubmit={(e) => void preview('badges', e)}>
      {scope !== 'badges' && <h3>{t('badges')}</h3>}
      <label>{t('testBadgesUrl')}<input type="url" value={badgesUrl} required onChange={(e) => { setBadgesUrl(e.target.value); setBadgeTabs([]); setBadgeSample(null); setBadgesGid(null); setBadgesPreview(null) }} /></label>
      <button type="button" onClick={() => void discover('badges')}>{t('loadBadgesSheets')}</button>
      {badgeTabs.length > 0 && <label>{t('badgesSheet')}<select value={badgesGid ?? ''} onChange={(e) => void loadSample('badges', badgesUrl, Number(e.target.value))}>
        <option value="" disabled>{t('selectSheet')}</option>{badgeTabs.map((tab) => <option key={tab.gid} value={tab.gid}>{t('sheetGid', { name: tab.title, gid: tab.gid })}</option>)}
      </select></label>}
      {badgeSample && <><SampleTable sample={badgeSample} />
        <h4>{t('badgesColumnMapping')}</h4>{badgeFields.map((field) => <label key={field}>{t(fieldLabels[field])}<input value={badgeMapping[field]} required onChange={(e) => { setBadgeMapping({ ...badgeMapping, [field]: e.target.value }); setBadgesPreview(null) }} /></label>)}
        {scope === 'badges' ? <div className="initial-badge-categories"><h4>{t('badgeCatalog')}</h4>
          {initialCategories.map((entry, index) => <div className="initial-badge-category" key={entry.id}>
            <label>{t('badgeCategoryName')}<input value={entry.name} required maxLength={80} onChange={(e) => {
              setInitialCategories((items) => items.map((item, position) => position === index ? { ...item, name: e.target.value } : item)); setBadgesPreview(null)
            }} /></label>
            <label>{t('badgeCategoryColor')}<input type="color" value={entry.color_hex} onChange={(e) => {
              setInitialCategories((items) => items.map((item, position) => position === index ? { ...item, color_hex: e.target.value } : item)); setBadgesPreview(null)
            }} /></label>
            <button type="button" disabled={initialCategories.length === 1} onClick={() => { setInitialCategories((items) => items.filter((_, position) => position !== index)); setBadgesPreview(null); setFormTouched(true) }}>{t('removeCategory')}</button>
          </div>)}
          <button type="button" onClick={() => { setInitialCategories((items) => [...items, { id: crypto.randomUUID(), name: '', color_hex: '#808080', sort_order: items.length }]); setBadgesPreview(null); setFormTouched(true) }}>{t('addCategory')}</button>
        </div> : <label>{t('automaticReplacementCategory')}<select value={category} onChange={(e) => { setCategory(e.target.value); setBadgesPreview(null) }}>
          <option value="">{t('notConfigured')}</option>{categoryNames.map((c) => <option key={c} value={c}>{c}</option>)}
        </select></label>}<button type="submit">{t('previewBadgesConnection')}</button></>}
    </form>}
    {(scope === 'all' || scope === 'badges') && badgesPreview && <PreviewPanel preview={badgesPreview} exampleLabels={t('badgesExampleLabels')} apply={() => void apply('badges', badgesPreview)} blankBadgeTab={blankBadgeTab} />}
  </section>
}

function SampleTable({ sample }: { sample: Sample }) {
  return <div className="table-scroll"><p>{t('sampleFrom', { name: sample.sheet.title })}</p><table><thead><tr>{sample.headers.map((h, i) => <th key={i}>{h || t('blankColumn', { index: i + 1 })}</th>)}</tr></thead>
    <tbody>{sample.rows.map((row, i) => <tr key={i}>{sample.headers.map((_, j) => <td key={j}>{row[j] ?? ''}</td>)}</tr>)}</tbody></table></div>
}

function PreviewPanel({ preview, exampleLabels, apply, disabled = false, blankBadgeTab = false }: { preview: Preview; exampleLabels: string; apply: () => void; disabled?: boolean; blankBadgeTab?: boolean }) {
  return <div className="preview" aria-label={t('configurationPreview')}>
    <h4>{preview.row_count === 1 ? t('previewOneRow') : t('previewRows', { count: preview.row_count })}</h4>
    {preview.already_imported && <p>{t('existingImportedTeams')}</p>}
    {preview.problems.length > 0 && <ul className="error">{preview.problems.map((p, i) => <li key={i}>{p}</li>)}</ul>}
    {blankBadgeTab && preview.row_count === 0 && preview.problems.length === 0
      ? <p>{t('emptyBadgeTabSetup')}</p>
      : <p>{t('missingColumns', { columns: preview.missing_columns.length ? preview.missing_columns.join(', ') : t('none') })}</p>}
    {preview.examples.length > 0 && <><p>{exampleLabels}</p><ul>{preview.examples.map((row, i) => <li key={i}>{row.join(' / ')}</li>)}</ul></>}
    {preview.problems.length === 0 && <button type="button" disabled={disabled} onClick={apply}>{t('confirmAndSave')}</button>}
  </div>
}
