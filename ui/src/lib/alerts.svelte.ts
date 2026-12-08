// Error-rate alerts of every opened connection: loaded from the server and
// announced once each, in the page and as a browser notification.

import { api } from './api'
import type { Notify } from './updates.svelte'
import type { Alert, AlertsResponse } from './types'

/** What alerts need from the rest of the app. */
export interface AlertHost {
  /** Running in the desktop app, which shows its own notifications. */
  desktop(): boolean
  notify: Notify
  /** Shows the errors behind an alert. */
  open(a: Alert): void
}

export class Alerts {
  list = $state<Alert[]>([])
  /** The server shows alerts as native notifications; a browser tab shows them itself. */
  native = $state(false)

  #host: AlertHost
  /** The newest notification seen per connection; undefined until the first load. */
  #seen: Map<string, number> | undefined

  constructor(host: AlertHost) {
    this.#host = host
  }

  /** The alert that is active on a connection, if any. */
  activeOn(conn: string): Alert | undefined {
    return this.list.find((a) => a.conn === conn && a.active)
  }

  clear() {
    this.list = []
  }

  async load() {
    let r: AlertsResponse
    try {
      r = await api<AlertsResponse>('/alerts')
    } catch {
      return
    }
    this.list = r.alerts
    this.native = r.native
    const first = !this.#seen
    const seen = (this.#seen ??= new Map())
    for (const a of r.alerts) {
      const was = seen.get(a.conn) ?? 0
      seen.set(a.conn, a.seq)
      // On the first load only alerts from the last minute are news.
      if (a.seq <= was || (first && (!a.notifiedAt || Date.now() - a.notifiedAt > 60e3))) continue
      this.announce(a)
    }
  }

  announce(a: Alert) {
    const text = `${a.count} ${a.count === 1 ? 'error' : 'errors'} in the last ${a.windowMins} minutes on ${a.name}.`
    this.#host.notify(text, 'err')
    if (this.native || this.#host.desktop() || typeof Notification === 'undefined' || Notification.permission !== 'granted') return
    try {
      const body = `${text}${a.top ? `\nMost frequent: ${a.top}${a.topService ? ` (${a.topService})` : ''}` : ''}`
      const n = new Notification(`Errors on ${a.name}`, { body, tag: `stackline-${a.conn}` })
      n.onclick = () => {
        window.focus()
        this.#host.open(a)
        n.close()
      }
    } catch {
      // Some browsers only allow notifications from a service worker; the toast is shown anyway.
    }
  }
}
