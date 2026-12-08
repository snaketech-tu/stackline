// Stackline's own updates: what the server found, installing one, and
// reloading the page once the new version answers.

import { api, post } from './api'
import { load, save } from './storage'
import type { Meta, UpdateState } from './types'

export type Notify = (text: string, kind?: 'ok' | 'err') => void

/** What updates need from the rest of the app. */
export interface UpdateHost {
  /** The version this page was loaded from. */
  version(): string | undefined
  /** Whether the server checks for updates by itself. */
  checks(): boolean
  notify: Notify
}

const BUSY = ['downloading', 'installing', 'restarting']

export class Updates {
  state = $state<UpdateState | null>(null)
  /** The update banner was dismissed for this version. */
  dismissed = $state(load('stackline-update-dismissed') ?? '')
  /** A newer version exists and the check is not still running. */
  available = $derived(!!this.state && this.state.releases.length > 0 && !['upToDate', 'idle', 'checking'].includes(this.state.phase))
  /** The newest release, if any. */
  latest = $derived(this.state?.releases[0])

  #host: UpdateHost
  #timer: ReturnType<typeof setTimeout> | null = null
  #waiting = false

  constructor(host: UpdateHost) {
    this.#host = host
  }

  /** Reads the state; polls quickly while something happens, otherwise every half hour. */
  async load(tries = 0) {
    if (this.#timer) clearTimeout(this.#timer)
    const installing = !!this.state && BUSY.includes(this.state.phase)
    try {
      this.state = await api<UpdateState>('/update')
    } catch {
      // The server going away mid-install means it is restarting into the new version.
      if (installing) {
        this.state = { ...this.state!, phase: 'restarting' }
        this.waitForRestart()
      }
      return
    }
    const p = this.state.phase
    if (p === 'restarting') {
      this.waitForRestart()
      return
    }
    // The server checks a moment after it starts; pick the result up when it lands.
    const startup = p === 'idle' && this.#host.checks() && tries < 30
    const pending = p === 'checking' || p === 'downloading' || p === 'installing' || startup
    this.#timer = setTimeout(() => this.load(pending ? tries + 1 : 0), pending ? 700 : 30 * 60e3)
  }

  async check() {
    this.state = await post<UpdateState>('/update/check', {})
  }

  async install() {
    this.state = await post<UpdateState>('/update/install', {})
    this.load()
  }

  dismiss() {
    const v = this.latest?.version ?? ''
    this.dismissed = v
    save('stackline-update-dismissed', v)
  }

  /** After an update the server restarts. Reload once the new version answers. */
  async waitForRestart() {
    if (this.#waiting) return
    this.#waiting = true
    const before = this.#host.version()
    for (let i = 0; i < 240; i++) {
      await new Promise((r) => setTimeout(r, 500))
      try {
        const m = await api<Meta>('/meta')
        if (m.version !== before) {
          location.reload()
          return
        }
      } catch {
        // Still restarting.
      }
    }
    this.#host.notify('Stackline did not come back after the update. Start it again by hand.', 'err')
  }
}
