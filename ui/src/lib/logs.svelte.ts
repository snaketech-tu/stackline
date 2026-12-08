// Filters of log streams: the Logs page's range, sources and query, and the
// level filters every stream shares. They live outside the views so that
// they survive switching pages.

import { SvelteSet } from 'svelte/reactivity'
import type { LogParams } from './api'
import { parseRange, presetFor, presetMs, presetText, rangeText, type Preset, type Range } from './timeframe'
import { load, save } from './storage'
import type { Level } from './types'

export type { Preset }
/** The ranges with a button of their own. `auto` starts at the oldest stored line. */
export const PRESETS: Preset[] = ['15m', '1h', '3h', '24h', '7d']
export const LEVELS: Level[] = ['ERROR', 'WARN', 'INFO', 'DEBUG']
/** What every log stream has: the levels shown and the open entries. */
export class LogFilters {
  levels = new SvelteSet<Level>(LEVELS)
  openRows = new SvelteSet<number>()

  /** Click shows only that level; with `add` (Shift-click) it is switched on or off. */
  pickLevel(l: Level, add: boolean) {
    if (add) {
      if (this.levels.has(l)) this.levels.delete(l)
      else this.levels.add(l)
      if (!this.levels.size) this.allLevels()
      return
    }
    const solo = this.levels.size === 1 && this.levels.has(l)
    this.levels.clear()
    for (const x of solo ? LEVELS : [l]) this.levels.add(x)
  }

  allLevels() {
    LEVELS.forEach((l) => this.levels.add(l))
  }

  /** Fewer than all levels are shown. */
  get soloLevels(): boolean {
    return this.levels.size < LEVELS.length
  }

  toggleRow(id: number) {
    if (this.openRows.has(id)) this.openRows.delete(id)
    else this.openRows.add(id)
  }

  /** Back to every level, nothing open. */
  resetFilters() {
    this.levels.clear()
    this.allLevels()
    this.openRows.clear()
  }
}

function loadRecent(): string[] {
  try {
    const v = JSON.parse(load('stackline-recent-ranges') ?? '[]')
    return Array.isArray(v) ? v.filter((t): t is string => typeof t === 'string').slice(0, 6) : []
  } catch {
    return []
  }
}

/** Filters of the logs view. Kept here so they survive switching views. */
export class LogsState extends LogFilters {
  /** Picked sources: full service names, or `stack:<name>` for a whole stack. Any of them matches. */
  sources = new SvelteSet<string>()
  q = $state('')
  /** The error group (fingerprint) the stream is narrowed to. */
  group = $state<string | null>(null)
  /** A range that ends now and moves with it; null for a fixed one (`from`, `to`). */
  preset = $state<Preset | null>('auto')
  from = $state(Date.now() - 3 * 3600e3)
  to = $state(Date.now())
  /** A fixed start that runs until now (`today`, `since 14:00`): `to` follows the clock. */
  openEnd = $state(false)
  /** Ranges picked in the range menu, newest first, as typed text. */
  recent = $state<string[]>(loadRecent())
  live = $state(false)
  collapse = $state(true)
  /** Error groups beside the stream (the default, so the stream starts high) or above it. */
  groupsAt = $state<'top' | 'side'>(load('stackline-groups-at') === 'top' ? 'top' : 'side')
  groupsOpen = $state(load('stackline-groups-open') !== '0')
  /** The log volume chart above the stream. Off by default on small screens, where it would push the lines down. */
  chartOpen = $state(load('stackline-chart-open') ? load('stackline-chart-open') === '1' : typeof innerWidth === 'undefined' || innerWidth > 760)
  /** The stream fills the window. */
  maxi = $state(false)

  /** Where `auto` starts: the oldest stored line, within the retention, at least 15 minutes back. */
  autoFrom: () => number
  constructor(autoFrom: () => number) {
    super()
    this.autoFrom = autoFrom
  }

  /** The time range to query: a preset or an open end ends now, a zoom is fixed. */
  window(): [number, number] {
    const now = Date.now()
    if (this.preset) return [this.preset === 'auto' ? Math.min(this.autoFrom(), now - 15 * 60e3) : now - (presetMs(this.preset) ?? 3600e3), now]
    if (this.openEnd) return [this.from, Math.max(now, this.from + 1000)]
    return [this.from, this.to]
  }

  /** The range follows the clock, so it is reloaded now and then and can be followed live. */
  get moving(): boolean {
    return !!this.preset || this.openEnd
  }

  /** The range as words: `last 3 hours`, `since 14:00`, `yesterday 22:00 – 02:00`. */
  rangeLabel(now = Date.now()): string {
    if (this.preset === 'auto') return 'all stored lines'
    if (this.preset) return presetText(this.preset)
    return rangeText(this.from, this.openEnd ? null : this.to, now)
  }

  /** Query parameters for the current filters. */
  params(): LogParams {
    const [from, to] = this.window()
    const p: LogParams = { from: Math.floor(from), to: Math.ceil(to), levels: [...this.levels].join(',') }
    if (this.moving) p.open = true
    const q = [this.q.trim(), this.group ? `fp:${this.group}` : ''].filter(Boolean).join(' ')
    if (q) p.q = q
    const stacks = [...this.sources].filter((s) => s.startsWith('stack:')).map((s) => s.slice(6))
    const services = [...this.sources].filter((s) => !s.startsWith('stack:'))
    if (stacks.length) p.stack = stacks.join(',')
    if (services.length) p.service = services.join(',')
    return p
  }

  setGroupsAt(v: 'top' | 'side') {
    this.groupsAt = v
    save('stackline-groups-at', v)
  }

  toggleChart() {
    this.chartOpen = !this.chartOpen
    save('stackline-chart-open', this.chartOpen ? '1' : '0')
  }

  toggleGroups() {
    this.groupsOpen = !this.groupsOpen
    save('stackline-groups-open', this.groupsOpen ? '1' : '0')
  }

  setPreset(p: Preset) {
    this.preset = p
    this.openEnd = false
    ;[this.from, this.to] = this.window()
  }

  zoom(from: number, to: number) {
    this.preset = null
    this.openEnd = false
    this.live = false
    this.from = from
    this.to = to
  }

  /** From a fixed time until now, following the clock. Live stays as it was. */
  since(from: number) {
    this.preset = null
    this.openEnd = true
    this.from = from
    this.to = Date.now()
  }

  setRange(r: Range) {
    if ('preset' in r) this.setPreset(r.preset)
    else if (r.to === null) this.since(r.from)
    else this.zoom(r.from, r.to)
  }

  /**
   * Reads a typed range (see `parseRange`) and shows it. Kept among the
   * recent ranges when `remember` is set. False when it means nothing.
   */
  applyText(text: string, remember = true): boolean {
    const r = parseRange(text)
    if (!r) return false
    this.setRange(r)
    if (remember) this.remember(text.trim())
    return true
  }

  remember(text: string) {
    this.recent = [text, ...this.recent.filter((t) => t.toLowerCase() !== text.toLowerCase())].slice(0, 6)
    save('stackline-recent-ranges', JSON.stringify(this.recent))
  }

  /**
   * Moves the range by its own length: earlier (-1) or later (1). A range
   * that would reach past now ends now and follows the clock again.
   */
  step(dir: -1 | 1) {
    const [a, z] = this.window()
    const len = z - a
    const now = Date.now()
    if (dir > 0 && this.moving) return
    if (dir > 0 && z + len >= now - 1000) {
      this.setPreset(presetFor(len))
      return
    }
    this.zoom(a + dir * len, z + dir * len)
  }

  /** Twice as long around the same middle, never past now. */
  zoomOut() {
    const [a, z] = this.window()
    const len = z - a
    const now = Date.now()
    if (this.moving) {
      if (this.preset !== 'auto') this.setPreset(presetFor(2 * len))
      return
    }
    const to = Math.min(now, z + len / 2)
    const from = to - 2 * len
    if (to >= now - 1000) this.setPreset(presetFor(2 * len))
    else this.zoom(from, to)
  }

  /**
   * The filters as the part of a link after `#`: `logs?c=…&t=1h&s=…`. With
   * `fixed`, a preset becomes the range it covers now, so the link shows the
   * same lines when it is opened later.
   */
  link(conn: string, fixed = false): string {
    const p = new URLSearchParams({ c: conn })
    if (!this.moving || fixed) {
      const [from, to] = this.window()
      p.set('t', `${Math.floor(from)}-${Math.ceil(to)}`)
    } else if (this.openEnd) p.set('t', `${Math.floor(this.from)}-now`)
    else if (this.preset !== 'auto') p.set('t', this.preset!)
    if (this.sources.size) p.set('s', [...this.sources].join(','))
    if (this.soloLevels) p.set('l', [...this.levels].join(','))
    if (this.q.trim()) p.set('q', this.q.trim())
    if (this.group) p.set('g', this.group)
    return 'logs?' + p.toString()
  }

  /** Shows what a link made by `link` describes. Values it does not know are left out. */
  applyLink(p: URLSearchParams) {
    this.reset()
    const t = p.get('t') ?? ''
    const range = /^(\d+)-(\d+|now)$/.exec(t)
    if (range && range[2] === 'now') this.since(+range[1])
    else if (range && +range[1] < +range[2]) this.zoom(+range[1], +range[2])
    else if (presetMs(t)) this.setPreset(t)
    this.sources.clear()
    for (const src of (p.get('s') ?? '').split(',')) if (src) this.sources.add(src)
    const levels = (p.get('l') ?? '').split(',').filter((l): l is Level => (LEVELS as string[]).includes(l))
    if (levels.length) {
      this.levels.clear()
      levels.forEach((l) => this.levels.add(l))
    }
    this.q = p.get('q') ?? ''
    this.group = p.get('g') || null
  }

  /** Puts back the sources last picked on a connection. */
  restoreSources(conn: string) {
    this.sources.clear()
    try {
      for (const k of JSON.parse(load(`stackline-sources-${conn}`) ?? '[]')) if (typeof k === 'string') this.sources.add(k)
    } catch {
      // A damaged entry means no picked sources.
    }
  }

  toggleSource(key: string) {
    if (this.sources.has(key)) this.sources.delete(key)
    else this.sources.add(key)
  }

  /** Back to the default filters. The picked sources stay: they are the services someone follows. */
  reset() {
    this.resetFilters()
    this.q = ''
    this.group = null
    this.live = false
    this.maxi = false
    this.setPreset('auto')
  }
}
