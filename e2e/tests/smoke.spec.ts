import { expect, test } from '@playwright/test'
import { TOKEN } from '../playwright.config'

// The built app with no Docker to reach (`--project smoke`, started by serve.mjs --smoke).
// CI runs this on Windows, where the other UI tests cannot run.

test('without Docker the page says so and what to do', async ({ page }) => {
  const res = await page.goto(`/?token=${TOKEN}#services`)
  expect(res?.headers()['content-security-policy']).toContain("frame-ancestors 'none'")
  const card = page.getByRole('alert')
  await expect(card.getByRole('heading')).toHaveText('Docker is not reachable on this computer')
  await expect(card.getByRole('button', { name: 'Try again now' })).toBeEnabled()
  await expect(card.getByRole('button', { name: 'Add an SSH server' })).toBeVisible()
  await card.getByText('Error details').click()
  await expect(card.locator('pre')).not.toBeEmpty()
})

test('preferences work without Docker, the shortcuts switch included', async ({ page }) => {
  await page.goto(`/?token=${TOKEN}#prefs`)
  const shortcuts = page.getByLabel('Single-key shortcuts')
  await expect(shortcuts).toBeChecked()
  await shortcuts.uncheck()
  await page.reload()
  await expect(shortcuts).not.toBeChecked()
})

test('a page from another origin cannot change anything', async ({ request }) => {
  const res = await request.post('/api/alerts/test', {
    headers: { Origin: 'http://127.0.0.1:3000', 'Sec-Fetch-Site': 'same-site', Cookie: `stackline_token=${TOKEN}` },
  })
  expect(res.status()).toBe(403)
})
