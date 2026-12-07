import { describe, expect, it } from 'vitest'
import { duration, parsePoint, parseRange, presetFor, presetMs } from './timeframe'

// Built from local parts, so the tests hold in any time zone. Tuesday 10 Nov 2026, 15:00.
const NOW = new Date(2026, 10, 10, 15, 0).getTime()
const local = (d: number, h: number, mi = 0) => new Date(2026, 10, d, h, mi).getTime()
const H = 3600e3

describe('duration', () => {
  it('reads English and German units, with a decimal point or comma', () => {
    expect(duration('90 min')).toBe(90 * 60e3)
    expect(duration('2h')).toBe(2 * H)
    expect(duration('1,5 Tage')).toBe(36 * H)
    expect(duration('3 weeks')).toBe(21 * 24 * H)
  })

  it('refuses what is not a length', () => {
    expect(duration('0m')).toBeNull()
    expect(duration('2 parsecs')).toBeNull()
    expect(duration('soon')).toBeNull()
  })
})

describe('presets', () => {
  it('names a length by its shortest preset', () => {
    expect(presetFor(90 * 60e3)).toBe('90m')
    expect(presetFor(2 * H)).toBe('2h')
    expect(presetFor(24 * H)).toBe('24h')
    expect(presetFor(48 * H)).toBe('2d')
  })

  it('turns a preset back into a length', () => {
    expect(presetMs('15m')).toBe(15 * 60e3)
    expect(presetMs('7d')).toBe(7 * 24 * H)
    expect(presetMs('auto')).toBeNull()
  })
})

describe('parsePoint', () => {
  it('reads clock times as the last time the clock showed them', () => {
    expect(parsePoint('14:00', NOW)).toBe(local(10, 14))
    expect(parsePoint('16:00', NOW)).toBe(local(9, 16))
  })

  it('reads days and times in either order', () => {
    expect(parsePoint('yesterday 14:00', NOW)).toBe(local(9, 14))
    expect(parsePoint('gestern um 14:00', NOW)).toBe(local(9, 14))
    expect(parsePoint('9.11. 8:30', NOW)).toBe(local(9, 8, 30))
    expect(parsePoint('2026-11-09T08:30', NOW)).toBe(local(9, 8, 30))
  })

  it('reads relative times to the minute', () => {
    expect(parsePoint('2h ago', NOW)).toBe(NOW - 2 * H)
    expect(parsePoint('vor 30m', NOW)).toBe(NOW - 30 * 60e3)
  })

  it('refuses dates that do not exist and bare numbers', () => {
    expect(parsePoint('31.11.2026', NOW)).toBeNull()
    expect(parsePoint('14', NOW)).toBeNull()
  })
})

describe('parseRange', () => {
  it('reads lengths that end now as presets', () => {
    expect(parseRange('last 2 hours', NOW)).toEqual({ preset: '2h' })
    expect(parseRange('15m', NOW)).toEqual({ preset: '15m' })
    expect(parseRange('auto', NOW)).toEqual({ preset: 'auto' })
  })

  it('reads open ranges that start at a fixed time', () => {
    expect(parseRange('today', NOW)).toEqual({ from: local(10, 0), to: null })
    expect(parseRange('since 14:00', NOW)).toEqual({ from: local(10, 14), to: null })
  })

  it('reads ranges with both ends', () => {
    expect(parseRange('14:00-14:30', NOW)).toEqual({ from: local(10, 14), to: local(10, 14, 30) })
    expect(parseRange('yesterday 22:00 to 02:00', NOW)).toEqual({ from: local(9, 22), to: local(10, 2) })
    expect(parseRange('14:05 +/- 5m', NOW)).toEqual({ from: local(10, 14, 0), to: local(10, 14, 10) })
    expect(parseRange('before 14:00', NOW)).toEqual({ from: local(10, 13), to: local(10, 14) })
  })

  it('refuses what it cannot read', () => {
    expect(parseRange('', NOW)).toBeNull()
    expect(parseRange('whenever', NOW)).toBeNull()
  })
})
