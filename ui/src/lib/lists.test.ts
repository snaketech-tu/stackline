import { describe, expect, it } from 'vitest'
import { compare, ListState } from './lists.svelte'

describe('compare', () => {
  it('orders numbers as numbers and text naturally', () => {
    expect([10, 9, 100].sort(compare)).toEqual([9, 10, 100])
    expect(['web-10', 'web-9', 'api'].sort(compare)).toEqual(['api', 'web-9', 'web-10'])
  })

  it('puts empty values last in either direction of the other value', () => {
    expect(['b', null, '', 'a', undefined].sort(compare)).toEqual(['a', 'b', null, '', undefined])
    expect(compare(null, '')).toBe(0)
  })
})

describe('ListState.sortBy', () => {
  it('goes ascending, descending, then back to the list order', () => {
    const l = new ListState()
    l.sortBy('cpu')
    expect(l.sort).toEqual({ col: 'cpu', desc: false })
    l.sortBy('cpu')
    expect(l.sort).toEqual({ col: 'cpu', desc: true })
    l.sortBy('cpu')
    expect(l.sort).toBeNull()
  })

  it('starts ascending again on another column', () => {
    const l = new ListState()
    l.sortBy('cpu')
    l.sortBy('cpu')
    l.sortBy('name')
    expect(l.sort).toEqual({ col: 'name', desc: false })
  })

  it('reset forgets the filter, tab, sort and cursor', () => {
    const l = new ListState()
    l.q = 'shop'
    l.tab = 'pinned'
    l.sortBy('name')
    l.cursor = 'demo/shop'
    l.reset()
    expect([l.q, l.tab, l.sort, l.cursor]).toEqual(['', 'all', null, null])
  })
})
