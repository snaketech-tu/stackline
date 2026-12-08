// What the UI says about each way of reaching Docker, in one place. The record is
// keyed by every ProviderKind, so a new provider does not type-check until it is
// described here: the same rule the server's `with_provider!` enforces.
import type { Connection, ConnectionOf, ProviderKind } from './types'

export interface ProviderInfo<K extends ProviderKind> {
  /** A word for badges and lists, e.g. SSH. */
  badge: string
  /** Docker runs on this computer, so trouble means Docker is not started rather than a server is down. */
  onThisComputer: boolean
  /** Where Docker is reached, as people read it. */
  target: (c: ConnectionOf<K>) => string
  /** The way there when it is not direct, e.g. a jump host. */
  via: (c: ConnectionOf<K>) => string | null
}

export const PROVIDERS: { [K in ProviderKind]: ProviderInfo<K> } = {
  ssh: {
    badge: 'SSH',
    onThisComputer: false,
    target: (c) => `${c.target}${c.port ? `:${c.port}` : ''}`,
    via: (c) => c.jump || null,
  },
  local: {
    badge: 'Local',
    onThisComputer: true,
    target: (c) => c.endpoint || 'Default Docker socket',
    via: () => null,
  },
}

/** The description of a connection's provider, typed to that connection. */
export function providerOf<K extends ProviderKind>(c: ConnectionOf<K>): ProviderInfo<K> {
  return PROVIDERS[c.kind]
}

export function targetOf<K extends ProviderKind>(c: ConnectionOf<K>): string {
  return providerOf(c).target(c)
}

export function viaOf<K extends ProviderKind>(c: ConnectionOf<K>): string | null {
  return providerOf(c).via(c)
}

export const badgeOf = (c: Connection): string => PROVIDERS[c.kind].badge
