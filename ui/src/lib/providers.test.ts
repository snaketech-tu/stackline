import { describe, expect, it } from 'vitest'
import { PROVIDERS, badgeOf, providerOf, targetOf, viaOf } from './providers'
import type { Connection } from './types'

const ssh: Connection = { id: 'p', name: 'Prod', kind: 'ssh', target: 'deploy@203.0.113.10', socket: '/var/run/docker.sock' }
const local: Connection = { id: 'local', name: 'This computer', kind: 'local' }

describe('providers', () => {
  it('describes where each connection reaches Docker', () => {
    expect(targetOf(ssh)).toBe('deploy@203.0.113.10')
    expect(targetOf({ ...ssh, port: 2222 })).toBe('deploy@203.0.113.10:2222')
    expect(targetOf(local)).toBe('Default Docker socket')
    expect(targetOf({ ...local, endpoint: 'tcp://127.0.0.1:2375' })).toBe('tcp://127.0.0.1:2375')
  })

  it('names the way there only when it is not direct', () => {
    expect(viaOf(ssh)).toBeNull()
    expect(viaOf({ ...ssh, jump: 'me@bastion' })).toBe('me@bastion')
    expect(viaOf(local)).toBeNull()
  })

  it('tells this computer from a server', () => {
    expect(providerOf(local).onThisComputer).toBe(true)
    expect(providerOf(ssh).onThisComputer).toBe(false)
    expect([badgeOf(ssh), badgeOf(local)]).toEqual(['SSH', 'Local'])
  })

  it('has an entry for every kind the server stores', () => {
    expect(Object.keys(PROVIDERS).sort()).toEqual(['local', 'ssh'])
  })
})
