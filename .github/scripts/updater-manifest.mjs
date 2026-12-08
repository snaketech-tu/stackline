// Builds latest.json, the manifest the desktop app's updater reads, from the
// signed installers of a release. It runs once, after every installer is
// uploaded: the installer jobs no longer write it themselves, because each one
// read, merged and wrote back the same file, so a job that ran again could
// leave out the platforms of the others.
//
//   node updater-manifest.mjs <folder with the .sig files> <tag> <owner/repo>
//
// Prints the manifest. Fails when an installer the updater needs is missing,
// so a release never ships a manifest without Windows, macOS or Linux.

import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'

/** The updater platforms each installer serves, by the end of its file name. */
export const INSTALLERS = [
  { pattern: /_x64-setup\.exe$/, platforms: ['windows-x86_64-nsis'] },
  // The plain key is what an app installed without a bundle type asks for.
  { pattern: /_x64_en-US\.msi$/, platforms: ['windows-x86_64', 'windows-x86_64-msi'] },
  { pattern: /_universal\.app\.tar\.gz$/, platforms: ['darwin-aarch64', 'darwin-x86_64', 'darwin-aarch64-app', 'darwin-x86_64-app'] },
  { pattern: /_amd64\.AppImage$/, platforms: ['linux-x86_64', 'linux-x86_64-appimage'] },
  { pattern: /_amd64\.deb$/, platforms: ['linux-x86_64-deb'] },
  { pattern: /\.x86_64\.rpm$/, platforms: ['linux-x86_64-rpm'] },
]

/**
 * @param {Record<string, string>} signatures installer file name → its .sig contents
 * @param {{ tag: string, repo: string, date: Date }} release
 */
export function manifest(signatures, { tag, repo, date }) {
  const platforms = {}
  const missing = []
  for (const { pattern, platforms: keys } of INSTALLERS) {
    const found = Object.keys(signatures).filter((name) => pattern.test(name))
    if (found.length !== 1) {
      missing.push(`${pattern} (${found.length ? found.join(', ') : 'none'})`)
      continue
    }
    const [name] = found
    // The tag's own download, not /latest/: a newer release must not answer for this manifest.
    const url = `https://github.com/${repo}/releases/download/${tag}/${encodeURIComponent(name)}`
    for (const key of keys) platforms[key] = { signature: signatures[name].trim(), url }
  }
  if (missing.length) throw new Error(`Expected exactly one installer for each of: ${missing.join('; ')}`)
  return { version: tag.replace(/^v/, ''), notes: '', pub_date: date.toISOString(), platforms }
}

/** Reads `<installer>.sig` files from a folder. */
export function readSignatures(dir) {
  const signatures = {}
  for (const file of readdirSync(dir)) {
    if (file.endsWith('.sig')) signatures[file.slice(0, -'.sig'.length)] = readFileSync(join(dir, file), 'utf8')
  }
  return signatures
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [dir, tag, repo] = process.argv.slice(2)
  if (!dir || !/^v\d/.test(tag ?? '') || !/^[\w.-]+\/[\w.-]+$/.test(repo ?? '')) {
    console.error('usage: node updater-manifest.mjs <folder with .sig files> <tag like v1.2.3> <owner/repo>')
    process.exit(2)
  }
  console.log(JSON.stringify(manifest(readSignatures(dir), { tag, repo, date: new Date() }), null, 2))
}
