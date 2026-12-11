export type TeamFilters = {
  registered?: boolean
  admitted?: boolean
  disqualified?: boolean
  violation?: boolean
}

export function parseTeamFilters(query: string): TeamFilters {
  const params = new URLSearchParams(query)
  const filters: TeamFilters = {}
  for (const key of ['registered', 'admitted', 'disqualified'] as const) {
    const value = params.get(key)
    if (value === 'true' || value === 'false') filters[key] = value === 'true'
  }
  if (params.get('violation') === 'true') filters.violation = true
  return filters
}

export function teamUrl(contestId: string, filters: TeamFilters, teamId?: string, editing = false) {
  const query = new URLSearchParams()
  for (const [key, value] of Object.entries(filters)) {
    if (value !== undefined) query.set(key, String(value))
  }
  const teamPath = teamId ? '/' + encodeURIComponent(teamId) + (editing ? '/edit' : '') : ''
  return `#/contests/${encodeURIComponent(contestId)}/teams${teamPath}${query.size ? '?' + query : ''}`
}
