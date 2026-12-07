import { describe, expect, it } from 'vitest'
import { markdown } from './markdown'

// Release notes come from GitHub, so nothing in them may reach the page as markup of its own.
describe('markdown', () => {
  it('escapes HTML everywhere: text, code and code blocks', () => {
    expect(markdown('<img src=x onerror=alert(1)>')).toBe('<p>&lt;img src=x onerror=alert(1)&gt;</p>')
    expect(markdown('`<b>`')).toBe('<p><code>&lt;b&gt;</code></p>')
    expect(markdown('```\n<script>x</script>\n```')).toBe('<pre>&lt;script&gt;x&lt;/script&gt;</pre>')
  })

  it('links only http and https addresses', () => {
    expect(markdown('[docs](https://example.com/a)')).toBe('<p><a href="https://example.com/a" target="_blank" rel="noreferrer">docs</a></p>')
    expect(markdown('[x](javascript:alert(1))')).not.toContain('<a')
  })

  it('cannot break out of a link with a quote', () => {
    const html = markdown('[x](https://example.com/"onmouseover="alert(1))')
    expect(html).not.toMatch(/href="[^"]*"onmouseover/)
  })

  it('reads headings, lists and emphasis', () => {
    expect(markdown('## Fixed\n- **bold** and _soft_\n- `code`')).toBe(
      '<h4>Fixed</h4>\n<ul>\n<li><b>bold</b> and <i>soft</i></li>\n<li><code>code</code></li>\n</ul>',
    )
  })

  it('joins an indented line to the list item above', () => {
    expect(markdown('- first\n  more')).toBe('<ul>\n<li>first more</li>\n</ul>')
  })
})
