// App-wide state: connections, the active connection's snapshot, settings,
// pins, update status and the current view. Components read it directly.

import { untrack } from 'svelte'
import { ApiError, api, fetchDeploys, post, put } from './api'
import { Alerts } from './alerts.svelte'
import { beforeEvent } from './events'
import { load, save } from './storage'
import { DockState } from './dock.svelte'
import { newLists, type ListView } from './lists.svelte'
import { LogsState } from './logs.svelte'
import { Updates } from './updates.svelte'
import type {
  Access, ActionRequest, Alert, Collect, ConnState, Connection, Deploy, DockerEvent, ErrorSummary, Level, Meta, ServiceRef, Settings, Snapshot, SnapshotResponse,
} from './types'

export type View = 'overview' | 'stacks' | 'services' | 'tasks' | 'nodes' | 'logs' | 'connections' | 'prefs'
/** Every page: its name, and the group the sidebar shows it in. */
export const VIEWS: [View, string, string][] = [
  ['overview', 'Overview', ''],
  ['stacks', 'Stacks', 'Workloads'],
  ['services', 'Services', 'Workloads'],
  ['tasks', 'Tasks', 'Workloads'],
  ['nodes', 'Nodes', 'Cluster'],
  ['logs', 'Logs', 'Logs'],
  ['connections', 'Connections', 'App'],
  ['prefs', 'Preferences', 'App'],
]
/** The lists, which have a cursor, tabs and a drill-down. */
export const LIST_VIEWS: View[] = ['stacks', 'services', 'tasks', 'nodes']

export type ServiceTab = 'overview' | 'events' | 'config' | 'logs' | 'errors'
export type Drawer =
  | { kind: 'service'; key: string; tab: ServiceTab }
  | { kind: 'node'; id: string }
  | { kind: 'connection'; id: string | null }
  | { kind: 'update' }
  | null

export type Theme = 'system' | 'light' | 'dark'

export { load, save }

/** The pin key of a service: `stack/service`. */
export const pinKey = (s: { stack: string; name: string }) => `${s.stack}/${s.name}`

/** A change waiting for a yes. `run` gets the number typed when the dialog asks for replicas. */
export interface Ask {
  title: string
  text: string
  /** The docker command it amounts to. */
  command?: string
  confirm: string
  danger?: boolean
  /** Asks for a number of replicas, starting at this one. */
  replicas?: number
  /** The service a scale is for, so the command can follow the typed number. */
  scaleOf?: string
  run: (replicas?: number) => Promise<void>
}

class AppState {
  meta = $state<Meta | null>(null)
  connections = $state<Connection[]>([])
  activeId = $state(load('stackline-conn') ?? 'local')
  /** Replaced as a whole on every refresh, so it needs no deep reactivity. */
  snap = $state.raw<Snapshot | null>(null)
  conn = $state<ConnState | null>(null)
  /** The state of every opened connection, by id, for the Connections list. */
  states = $state.raw<Record<string, ConnState>>({})
  pins = $state<string[]>([])
  /** Which services of the active connection have their logs collected. */
  collect = $state<Collect>({ only: false, services: [] })
  /** Whether the active connection allows changes. Read-only until someone switches it off. */
  access = $state<Access>({ writable: false, forced: false })
  /** A change waiting for a yes in the confirm dialog. */
  ask = $state<Ask | null>(null)
  errors = $state.raw<ErrorSummary | null>(null)
  /** Deploys of the last 24 hours, newest first, with the errors new since each. */
  deploys = $state.raw<Deploy[]>([])
  /** Error groups that first showed up after a deploy, by fingerprint. */
  newSinceDeploy = $derived(new Map(this.deploys.flatMap((d) => d.newErrors.map((g) => [g.fp, d] as const))))
  settings = $state<Settings | null>(null)
  updates = new Updates({
    version: () => this.meta?.version,
    checks: () => !!this.settings?.checkUpdates,
    notify: (text, kind) => this.notify(text, kind),
  })
  view = $state<View>('overview')
  /** What the address says after the page name: `services?stack=shop` narrows the services to one stack. */
  params = $state.raw(new URLSearchParams())
  drawer = $state<Drawer>(null)
  /** The inspector covers the list instead of standing beside it. */
  inspectorFull = $state(load('stackline-drawer-full') === '1')
  palette = $state(false)
  /** What the command palette starts with. */
  paletteQ = $state('')
  help = $state(false)
  /** The stack the lists are narrowed to (the top bar's stack picker); empty for all stacks. */
  scope = $state('')
  /** Filter, tab, sort and cursor of each list. */
  lists = newLists()
  /** The log workspace at the bottom. */
  dock = new DockState()
  theme = $state<Theme>((load('stackline-theme') as Theme) || 'system')
  /** Single-character shortcuts (j, /, g l…). People using speech input may need them off (WCAG 2.1.4). */
  shortcuts = $state(load('stackline-shortcuts') !== '0')
  toast = $state<{ text: string; kind: 'ok' | 'err' } | null>(null)
  /** Set when the API cannot be used at all (server gone, signed out). */
  fatal = $state<string | null>(null)
  now = $state(Date.now())

  logs = new LogsState(() => {
    const now = Date.now()
    const keep = now - (this.settings?.retentionDays ?? 2) * 86400e3
    const oldest = this.errors?.oldest ? this.errors.oldest / 1000 : now - 3 * 3600e3
    return Math.max(keep, oldest)
  })

  /** Error-rate alerts of every opened connection. */
  alerts = new Alerts({
    desktop: () => !!this.meta?.desktop,
    notify: (text, kind) => this.notify(text, kind),
    open: (a) => this.openAlert(a),
  })

  active = $derived(this.connections.find((c) => c.id === this.activeId))
  activeAlert = $derived(this.alerts.activeOn(this.activeId))

  services: ServiceRef[] = $derived(
    (this.snap?.stacks ?? []).flatMap((st) => st.services.map((s) => ({ ...s, kind: st.kind, key: pinKey(s) }))),
  )

  pinnedServices: ServiceRef[] = $derived(
    this.pins.map((k) => this.services.find((s) => s.key === k)).filter((s): s is ServiceRef => !!s),
  )

  constructor() {
    this.logs.restoreSources(this.activeId)
    this.dock.restore(this.activeId)
    this.scope = load(`stackline-scope-${this.activeId}`) ?? ''
    // Filters survive moving around the app and restarting it. Sources are kept per connection.
    $effect.root(() => {
      $effect(() => {
        const v = JSON.stringify([...this.logs.sources])
        save(`stackline-sources-${untrack(() => this.activeId)}`, v)
      })
      // The address of the Logs page follows its filters, so it can be bookmarked,
      // reloaded or copied. Replaced in place: filters are not steps of Back.
      $effect(() => {
        if (this.view !== 'logs') return
        const h = '#' + this.logs.link(this.activeId)
        if (location.hash !== h) history.replaceState(history.state, '', h)
      })
      $effect(() => {
        save(`stackline-scope-${untrack(() => this.activeId)}`, this.scope)
      })
      // The filter and tab of each list survive a restart.
      $effect(() => {
        for (const [v, l] of Object.entries(this.lists)) save(`stackline-list-${v}`, JSON.stringify({ q: l.q, tab: l.tab }))
      })
      // A stack that is gone (removed, or another connection) no longer narrows the lists.
      $effect(() => {
        const stacks = this.snap?.stacks
        if (stacks && this.scope && !stacks.some((s) => s.name === this.scope)) untrack(() => (this.scope = ''))
      })
    })
  }

  /** The connection a link opened before the connections were loaded. */
  #linkConn: string | null = null
  #timer: ReturnType<typeof setTimeout> | null = null
  #toastTimer: ReturnType<typeof setTimeout> | null = null
  #seq = 0

  async init() {
    this.applyTheme(this.theme)
    this.route()
    window.addEventListener('hashchange', () => this.route())
    setInterval(() => (this.now = Date.now()), 5000)
    try {
      const [meta, connections, settings] = await Promise.all([
        api<Meta>('/meta'),
        api<Connection[]>('/connections'),
        api<Settings>('/settings'),
      ])
      this.meta = meta
      this.connections = connections
      this.settings = settings
      if (!connections.some((c) => c.id === this.activeId)) {
        const missing = this.#linkConn
        this.activeId = connections.find((c) => c.id === load('stackline-conn'))?.id ?? connections[0]?.id ?? 'local'
        if (missing) this.notify(`This link is for the connection “${missing}”, which is not set up here. It shows ${this.active?.name ?? 'another one'} instead.`, 'err')
        else this.logs.restoreSources(this.activeId)
        this.dock.restore(this.activeId)
        this.scope = load(`stackline-scope-${this.activeId}`) ?? ''
      } else if (this.#linkConn) save('stackline-conn', this.activeId)
      this.#linkConn = null
    } catch (e) {
      this.fatal = this.describe(e)
      return
    }
    this.updates.load()
    this.poll()
    this.alerts.load()
    // Only while alerts are on: the server has nothing to say otherwise.
    setInterval(() => (this.settings?.alertEnabled ? this.alerts.load() : this.alerts.clear()), 15000)
  }

  /**
   * Shows the errors behind an alert: its connection, every service (the
   * alert counts them all, so picked sources would hide some), errors only,
   * over the alert's own window.
   */
  openAlert(a: Alert) {
    this.select(a.conn)
    this.showLogs([], ['ERROR'])
    this.logs.sources.clear()
    const now = Date.now()
    this.logs.zoom(now - a.windowMins * 60e3, now)
  }

  /** What a service logged from just before a deploy to 10 minutes after it. */
  showDeploy(e: DockerEvent) {
    this.showLogs([e.service])
    this.logs.zoom(e.ts / 1000 - 60e3, Math.min(Date.now(), e.ts / 1000 + 10 * 60e3))
  }

  /**
   * The lines a replica printed in the 2 minutes before it stopped or
   * crashed: usually where the reason is.
   */
  showEvent(e: DockerEvent) {
    this.showLogs([e.service])
    const [from, to] = beforeEvent(e)
    this.logs.zoom(from, to)
    this.logs.q = `replica:${e.replica}`
  }

  /** The stored range of the active connection: at most `max` ms back, at least 15 minutes. */
  storedRange(max: number): { from: number; to: number } {
    const to = Date.now()
    const oldest = this.errors?.oldest ? this.errors.oldest / 1000 : 0
    return { from: Math.floor(Math.max(to - max, Math.min(oldest, to - 15 * 60e3))), to }
  }

  /** The state of a connection: the active one from its own refresh, others from the list of all. */
  stateOf(id: string): ConnState | null {
    return id === this.activeId ? this.conn : (this.states[id] ?? null)
  }

  describe(e: unknown): string {
    if (e instanceof ApiError && e.status === 401)
      return 'This page is not signed in. Open Stackline with the link it printed when it started.'
    if (e instanceof ApiError) return e.message
    return 'Stackline is not responding. Is it still running?'
  }

  route() {
    const hash = location.hash.slice(1)
    const at = hash.indexOf('?')
    const h = (at < 0 ? hash : hash.slice(0, at)) as View
    this.view = VIEWS.some(([v]) => v === h) ? h : 'overview'
    const params = new URLSearchParams(at < 0 ? '' : hash.slice(at + 1))
    this.params = this.view === 'logs' ? new URLSearchParams() : params
    if (this.view === 'logs' && at >= 0) this.openLink(params)
  }

  /** Opens a log link: its connection, then its filters. */
  openLink(p: URLSearchParams) {
    const c = p.get('c')
    if (c && c !== this.activeId) {
      // While the connections are still loading, init checks this one.
      if (!this.connections.length) {
        this.activeId = c
        this.#linkConn = c
      } else if (this.connections.some((x) => x.id === c)) this.select(c)
      else this.notify(`This link is for the connection “${c}”, which is not set up here. It shows ${this.active?.name ?? 'this one'} instead.`, 'err')
    }
    this.logs.applyLink(p)
  }

  /** The address of the current Logs view, with its range fixed, for others to open. */
  logLink(): string {
    return `${location.origin}${location.pathname}#${this.logs.link(this.activeId, true)}`
  }

  go(view: View) {
    if (location.hash.slice(1) === view) this.view = view
    else location.hash = view
  }

  /**
   * Opens a list narrowed by `params` (`stack`, `service` or `node`), as a
   * step of Back, so Back returns to the list it came from.
   */
  drill(view: View, params: Record<string, string> = {}, cursor?: string) {
    if (cursor !== undefined && (LIST_VIEWS as string[]).includes(view)) this.lists[view as ListView].cursor = cursor
    const q = new URLSearchParams(params).toString()
    const h = q ? `${view}?${q}` : view
    if (location.hash.slice(1) === h) this.route()
    else location.hash = h
  }

  /** The services list on a tab, all stacks unless the picker narrows them. */
  showServices(tab: 'all' | 'attention' | 'pinned' = 'all') {
    const l = this.lists.services
    l.q = ''
    l.tab = tab
    this.drill('services')
  }

  setInspectorFull(v: boolean) {
    this.inspectorFull = v
    save('stackline-drawer-full', v ? '1' : '0')
  }

  /** When `g` was pressed: the next key picks a page (g s, g l…) and is not a list's key. */
  goAt = 0
  awaitingGo(): boolean {
    return Date.now() - this.goAt < 1000
  }

  /** Opens the command palette, optionally with text already typed. */
  openPalette(q = '') {
    this.paletteQ = q
    this.palette = true
  }

  select(id: string) {
    if (id === this.activeId) return
    this.activeId = id
    save('stackline-conn', id)
    this.snap = null
    this.conn = null
    this.errors = null
    this.pins = []
    this.collect = { only: false, services: [] }
    this.access = { writable: false, forced: false }
    this.ask = null
    this.drawer = null
    this.logs.reset()
    this.logs.restoreSources(id)
    for (const l of Object.values(this.lists)) l.reset()
    this.scope = load(`stackline-scope-${id}`) ?? ''
    this.dock.restore(id)
    this.poll()
  }

  /** Refreshes the active connection now and then on the configured interval. */
  async poll() {
    if (this.#timer) clearTimeout(this.#timer)
    const seq = ++this.#seq
    const id = this.activeId
    const started = Date.now()
    try {
      const now = Date.now()
      const [res, errors, deploys, states] = await Promise.all([
        api<SnapshotResponse>(`/c/${encodeURIComponent(id)}/snapshot`),
        api<ErrorSummary>(`/c/${encodeURIComponent(id)}/errors`).catch(() => null),
        fetchDeploys(id, { from: now - 24 * 3600e3, to: now + 60e3 }).catch(() => null),
        api<Record<string, ConnState>>('/connections/states').catch(() => null),
      ])
      if (seq !== this.#seq) return
      this.conn = res.state
      if (res.snapshot) this.snap = res.snapshot
      this.pins = res.pins
      // A switch flipped while this refresh was on its way is newer than what it brings.
      if (!this.#collectBusy && this.#collectAt < started) this.collect = res.collect ?? { only: false, services: [] }
      if (!this.#accessBusy && this.#accessAt < started) this.access = res.access ?? { writable: false, forced: false }
      if (errors) this.errors = errors
      if (deploys) this.deploys = deploys
      if (states) this.states = states
      this.fatal = null
    } catch (e) {
      if (seq !== this.#seq) return
      if (e instanceof ApiError && e.status === 404) {
        await this.reloadConnections()
        if (this.activeId !== id) return
      }
      if (!(e instanceof ApiError) || e.status === 401) this.fatal = this.describe(e)
    }
    const connecting = this.conn?.status !== 'connected'
    const every = connecting ? 1500 : Math.max(2, this.settings?.refreshSecs ?? 10) * 1000
    this.#timer = setTimeout(() => this.poll(), document.hidden ? Math.max(every, 30000) : every)
  }

  /**
   * Answers the question about another host behind the active connection:
   * keep the logs stored from the host before, or delete them.
   */
  async acceptHost(keep: boolean) {
    const id = this.activeId
    try {
      await post(`/c/${encodeURIComponent(id)}/host`, { keep })
      if (this.conn && id === this.activeId) this.conn = { ...this.conn, otherHost: false }
      this.notify(keep ? 'Kept the old logs. Collecting goes on.' : 'Deleted the old logs. Collecting starts over.', 'ok')
    } catch (e) {
      this.notify(this.describe(e), 'err')
    }
  }

  async reloadConnections() {
    this.connections = await api<Connection[]>('/connections')
    if (!this.connections.some((c) => c.id === this.activeId) && this.connections[0]) this.select(this.connections[0].id)
  }

  isPinned(key: string): boolean {
    return this.pins.includes(key)
  }

  async togglePin(key: string) {
    const before = this.pins
    const next = before.includes(key) ? before.filter((k) => k !== key) : [...before, key]
    this.pins = next
    try {
      this.pins = await put<string[]>(`/c/${encodeURIComponent(this.activeId)}/pins`, next)
    } catch (e) {
      this.pins = before
      this.notify(this.describe(e), 'err')
    }
  }

  /** True when the logs of this service (full name) are collected. */
  collects(name: string): boolean {
    return this.collect.services.includes(name) === this.collect.only
  }

  #collectBusy = 0
  #collectAt = 0
  #accessBusy = 0
  #accessAt = 0

  /** Switches read-only mode of the active connection. Switching it off asks first. */
  setWritable(on: boolean) {
    if (this.access.forced) {
      this.notify('Stackline was started with --read-only, so nothing can be changed. Start it without the flag to allow changes.', 'err')
      return
    }
    const name = this.active?.name ?? 'this connection'
    const send = async () => {
      this.#accessBusy++
      try {
        const conn = this.activeId
        const a = await put<Access>(`/c/${encodeURIComponent(conn)}/access`, { writable: on })
        if (conn !== this.activeId) return
        this.access = a
        this.#accessAt = Date.now()
        this.notify(on ? `Changes are allowed on ${name}. Each one still asks first.` : `${name} is read-only again.`)
      } finally {
        this.#accessAt = Date.now()
        this.#accessBusy--
      }
    }
    if (!on) {
      send().catch((e) => this.notify(this.describe(e), 'err'))
      return
    }
    this.ask = {
      title: `Allow changes on ${name}?`,
      text: 'Stackline can then restart, stop, start and scale services here. It never creates or removes anything, and every change asks first and shows the docker command it runs. This stays on for this connection until you switch it back.',
      confirm: 'Allow changes',
      run: send,
    }
  }

  /** Asks to make a change, showing the docker command it runs, and makes it on a yes. */
  async act(req: ActionRequest, title: string) {
    if (!this.access.writable) return
    const conn = this.activeId
    const path = `/c/${encodeURIComponent(conn)}/action`
    let command = ''
    // The plan shown; the server refuses to run another one (a container replaced meanwhile).
    let plan: string | undefined
    try {
      if (req.action !== 'scale') ({ command, plan } = await post<{ command: string; plan: string }>(path, { ...req, dry: true }))
    } catch (e) {
      this.notify(this.describe(e), 'err')
      return
    }
    if (conn !== this.activeId) return
    this.ask = {
      title,
      text: req.action === 'stop' ? 'The containers stay stopped until someone starts them again.' : req.action === 'scale' ? 'Swarm starts or removes tasks until this many run. 0 stops the service.' : '',
      command,
      replicas: req.action === 'scale' ? (req.replicas ?? 1) : undefined,
      scaleOf: req.action === 'scale' ? req.service : undefined,
      confirm: req.action === 'restart' ? 'Restart' : req.action === 'stop' ? 'Stop' : req.action === 'start' ? 'Start' : 'Scale',
      danger: req.action === 'stop',
      run: async (n) => {
        const r = await post<{ done: string }>(path, { ...req, replicas: n ?? req.replicas, expect: plan })
        this.notify(r.done)
        if (conn === this.activeId) this.poll()
      },
    }
  }

  async saveCollect(next: Collect) {
    const before = this.collect
    this.collect = next
    this.#collectBusy++
    try {
      this.collect = await put<Collect>(`/c/${encodeURIComponent(this.activeId)}/collect`, next)
      this.#collectAt = Date.now()
    } catch (e) {
      this.collect = before
      this.notify(this.describe(e), 'err')
    } finally {
      this.#collectBusy--
    }
  }

  /** Switches log collection of these services (full names) on or off. */
  setCollects(names: string[], on: boolean) {
    const { only, services } = this.collect
    const listed = on === only
    const rest = services.filter((s) => !names.includes(s))
    this.saveCollect({ only, services: listed ? [...rest, ...names] : rest })
  }

  /**
   * Collect every service, or only chosen ones. Choosing starts from the
   * pinned services, since those are the ones someone follows.
   */
  setCollectOnly(only: boolean) {
    if (only === this.collect.only) return
    const services = only ? this.pinnedServices.map((s) => s.fullName).filter((n) => this.collects(n)) : []
    this.saveCollect({ only, services })
  }

  /** Starts deleting the stored lines of one service (full name) of the active connection. */
  async clearService(name: string) {
    await post(`/c/${encodeURIComponent(this.activeId)}/usage/clear`, { service: name })
    this.notify(`Deleting the stored lines of ${name}. This runs in the background; Preferences shows when it is done.`)
  }

  setShortcuts(on: boolean) {
    this.shortcuts = on
    save('stackline-shortcuts', on ? '1' : '0')
  }

  /** Whether a key press may run a shortcut: keys that type a character only while shortcuts are on. */
  keyAllowed(e: KeyboardEvent): boolean {
    return this.shortcuts || e.key.length !== 1
  }

  /** The theme button in the top bar: system → light → dark → system. */
  cycleTheme() {
    this.setTheme(({ system: 'light', light: 'dark', dark: 'system' } as const)[this.theme])
  }

  openService(key: string, tab: ServiceTab = 'overview') {
    this.drawer = { kind: 'service', key, tab }
  }

  /** Opens the logs view. Given sources (full service names or `stack:<name>`) replace the picked ones. */
  showLogs(sources: string[] = [], levels?: Level[]) {
    this.logs.reset()
    if (sources.length) {
      this.logs.sources.clear()
      for (const s of sources) this.logs.sources.add(s)
    }
    if (levels) {
      this.logs.levels.clear()
      levels.forEach((l) => this.logs.levels.add(l))
    }
    this.drawer = null
    this.go('logs')
  }

  /**
   * Opens the logs view narrowed to one error group. The picked sources stay
   * unless none of them can show it: then the view would be empty.
   */
  showGroup(fp: string, services: string[] = []) {
    const picked = [...this.logs.sources]
    const stackOf = (name: string) => this.services.find((s) => s.fullName === name)?.stack
    const shown = services.some((n) => picked.includes(n) || picked.includes(`stack:${stackOf(n)}`))
    this.showLogs()
    if (picked.length && services.length && !shown) this.logs.sources.clear()
    this.logs.group = fp
  }

  setTheme(t: Theme) {
    this.theme = t
    save('stackline-theme', t)
    this.applyTheme(t)
    if (this.settings && this.settings.theme !== t) {
      const s = { ...this.settings, theme: t }
      put<Settings>('/settings', s).then((r) => (this.settings = r)).catch(() => {})
    }
  }

  applyTheme(t: Theme) {
    const r = document.documentElement
    if (t === 'system') delete r.dataset.theme
    else r.dataset.theme = t
  }

  async saveSettings(s: Settings) {
    this.settings = await put<Settings>('/settings', s)
  }

  async copy(text: string, done = 'Copied to the clipboard.') {
    try {
      await navigator.clipboard.writeText(text)
      this.notify(done)
    } catch {
      this.notify('The clipboard is not available here.', 'err')
    }
  }

  notify(text: string, kind: 'ok' | 'err' = 'ok') {
    this.toast = { text, kind }
    if (this.#toastTimer) clearTimeout(this.#toastTimer)
    this.#toastTimer = setTimeout(() => (this.toast = null), kind === 'err' ? 6000 : 3500)
  }

  /** Opens a link in the system browser. The desktop window cannot open new tabs itself. */
  open(url: string) {
    if (this.meta?.desktop) post('/open', { url }).catch((e) => this.notify(this.describe(e), 'err'))
    else window.open(url, '_blank', 'noopener')
  }
}

export const app = new AppState()
