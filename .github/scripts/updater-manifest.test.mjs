import assert from 'node:assert/strict'
import { test } from 'node:test'
import { manifest } from './updater-manifest.mjs'

const release = { tag: 'v1.2.3', repo: 'owner/app', date: new Date('2026-01-02T03:04:05Z') }
const all = {
  'App_1.2.3_x64-setup.exe': 'sig-nsis\n',
  'App_1.2.3_x64_en-US.msi': 'sig-msi',
  'App_universal.app.tar.gz': 'sig-mac',
  'App_1.2.3_amd64.AppImage': 'sig-appimage',
  'App_1.2.3_amd64.deb': 'sig-deb',
  'App-1.2.3-1.x86_64.rpm': 'sig-rpm',
}

test('every platform the updater asks for is in the manifest', () => {
  const m = manifest(all, release)
  assert.equal(m.version, '1.2.3')
  assert.equal(m.pub_date, '2026-01-02T03:04:05.000Z')
  assert.deepEqual(Object.keys(m.platforms).sort(), [
    'darwin-aarch64', 'darwin-aarch64-app', 'darwin-x86_64', 'darwin-x86_64-app',
    'linux-x86_64', 'linux-x86_64-appimage', 'linux-x86_64-deb', 'linux-x86_64-rpm',
    'windows-x86_64', 'windows-x86_64-msi', 'windows-x86_64-nsis',
  ])
  // What 0.8.0 asked for and 0.9.0's first manifest lacked.
  assert.deepEqual(m.platforms['windows-x86_64-nsis'], {
    signature: 'sig-nsis',
    url: 'https://github.com/owner/app/releases/download/v1.2.3/App_1.2.3_x64-setup.exe',
  })
  assert.equal(m.platforms['windows-x86_64'].url, m.platforms['windows-x86_64-msi'].url)
})

test('a missing or doubled installer fails instead of shipping a partial manifest', () => {
  const { ['App_1.2.3_x64-setup.exe']: _, ...noWindows } = all
  assert.throws(() => manifest(noWindows, release), /x64-setup/)
  assert.throws(() => manifest({ ...all, 'Old_1.2.2_x64-setup.exe': 'x' }, release), /x64-setup/)
})
