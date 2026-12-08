import { describe, expect, it } from 'vitest'
import { ago, bytes, escapeHtml, marks, patternParts, pct, searchTerms, tidy } from './format'

describe('numbers', () => {
  it('shows sizes in binary units with one decimal below 100', () => {
    expect(bytes(512)).toBe('512 B')
    expect(bytes(1536)).toBe('1.5 KB')
    expect(bytes(738 * 1024 * 1024)).toBe('738 MB')
    expect(bytes(null)).toBe('–')
  })

  it('shows a dash for values that are not known', () => {
    expect(pct(undefined)).toBe('–')
    expect(pct(8.06, 1)).toBe('8.1%')
  })

  it('says how long ago in the largest unit that fits', () => {
    const now = 1_000_000_000
    expect(ago(now - 5e3, now)).toBe('5s ago')
    expect(ago(now - 5 * 60e3, now)).toBe('5m ago')
    expect(ago(now - 47 * 3600e3, now)).toBe('47h ago')
    expect(ago(now - 72 * 3600e3, now)).toBe('3d ago')
    expect(ago(null, now)).toBe('–')
  })
})

describe('search', () => {
  it('keeps free words and leaves out key:value filters', () => {
    expect(searchTerms('Timeout  level:error  db')).toEqual(['timeout', 'db'])
  })

  it('marks every term, whatever its case, in reading order', () => {
    expect(marks('DB timeout after db retry', ['db', 'retry'])).toEqual([
      { t: 'DB', m: true },
      { t: ' timeout after ', m: false },
      { t: 'db', m: true },
      { t: ' ', m: false },
      { t: 'retry', m: true },
    ])
    expect(marks('nothing', [])).toEqual([{ t: 'nothing', m: false }])
  })
})

describe('log lines', () => {
  it('drops the timestamp and level the stream already shows', () => {
    expect(tidy('2026-11-10 14:00:01.123 ERROR connection refused')).toBe('connection refused')
    expect(tidy('[Warning] disk almost full')).toBe('disk almost full')
  })

  it('keeps a line that is only a prefix', () => {
    expect(tidy('ERROR')).toBe('ERROR')
  })

  it('splits a pattern into text and placeholders', () => {
    expect(patternParts('took <n> ms for <ip>')).toEqual([
      { text: 'took ', v: false },
      { text: '<n>', v: true },
      { text: ' ms for ', v: false },
      { text: '<ip>', v: true },
    ])
  })
})

describe('escapeHtml', () => {
  it('leaves nothing that could open a tag or leave an attribute', () => {
    // Stack and service names come from Docker labels, which whoever deploys can set.
    expect(escapeHtml(`<img src=x onerror="alert('x')">&`)).toBe('&lt;img src=x onerror=&quot;alert(&#39;x&#39;)&quot;&gt;&amp;')
    expect(escapeHtml('shop_api')).toBe('shop_api')
  })
})