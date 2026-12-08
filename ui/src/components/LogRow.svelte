<script lang="ts">
  // One entry of a log stream. A click anywhere on the row expands it; for the
  // keyboard and screen readers the time is the button that does it, so the
  // row holds buttons side by side instead of a button inside a button.
  import { app } from '../lib/state.svelte'
  import { firstLine, hms, marks, tidy } from '../lib/format'
  import type { Entry } from '../lib/types'
  import Icon from './Icon.svelte'

  let { e, n = 1, open, ontoggle, terms = [], service = true, onservice, oncontext }: {
    e: Entry; n?: number; open: boolean; ontoggle: () => void; terms?: string[]; service?: boolean
    /** Narrows the stream to this entry's service. */
    onservice?: () => void
    /** Shows the lines around this entry. */
    oncontext?: () => void
  } = $props()

  const short = (id: string) => (id.length > 12 ? id.slice(0, 12) : id)
  let lines = $derived(e.text.split('\n'))
  // A collapsed row shows one line, cut short: a very long line (a big JSON
  // body, say) is costly to lay out and is cut off on screen anyway.
  const HEAD = 400
  let line1 = $derived(tidy(firstLine(e.text)))
  let head = $derived(line1.length > HEAD ? line1.slice(0, HEAD) + '…' : line1)
  /** What the collapsed row leaves out of its first line, said on the row so a cut line never looks complete. */
  let cut = $derived(Math.max(0, line1.length - HEAD))
  // An open entry shows its first lines until asked for all of them.
  const FIRST = 200
  let all = $state(false)
  let visible = $derived(all ? lines : lines.slice(0, FIRST))
  // The hover actions are drawn once the row is first pointed at or focused:
  // with thousands of rows, drawing them for every row made scrolling slow.
  let hot = $state(false)

  function key(ev: KeyboardEvent) {
    if (ev.key === 'c' && app.keyAllowed(ev)) app.copy(e.text)
  }
</script>

<!-- The row's click is a larger target for the pointer; the time button is the same action for the keyboard. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="row {e.level}" class:open
  onclick={(ev) => { if (!(ev.target as HTMLElement).closest('button,.detail')) ontoggle() }}
  onpointerenter={() => (hot = true)} onfocusin={() => (hot = true)}>
  <button class="ts toggle" aria-expanded={open} onclick={ontoggle} onkeydown={key}
    aria-label="{e.level} at {hms(e.ts / 1000).slice(0, 8)}{service ? ` from ${e.service}` : ''}: {open ? 'collapse' : 'expand'}">{hms(e.ts / 1000).slice(0, 12)}</button>
  <span class="lvl {e.level}">{e.level}</span>
  {#if service}
    <button class="svc" title="Show only {e.service}" onclick={() => onservice?.()}>{e.service}<span class="muted">.{e.replica}</span></button>
  {/if}
  <span class="msg">{#if !open}<span class="mt">{#each marks(head, terms) as m, i (i)}{#if m.m}<mark>{m.t}</mark>{:else}{m.t}{/if}{/each}</span>{#if cut}<span class="rep" title="A long line: click to read all of it">+{cut.toLocaleString()} chars</span>{/if}{#if e.lines > 1}<span class="rep" title="Multi-line entry, reassembled per replica">{e.lines} lines</span>{/if}{/if}{#if n > 1}<span class="rep">+{n - 1} similar</span>{/if}</span>
  {#if hot || open}<span class="ra">
    {#if service && onservice}<button class="ib" title="Only {e.service}" aria-label="Only {e.service}" onclick={() => onservice?.()}><Icon name="filter" size={13} /></button>{/if}
    {#if oncontext}<button class="ib" title="Show what this container printed 30 s before and after" aria-label="Show 30 seconds around it" onclick={() => oncontext?.()}><Icon name="clock" size={13} /></button>{/if}
    <button class="ib" title="Copy (c)" aria-label="Copy" onclick={() => app.copy(e.text)}><Icon name="copy" size={13} /></button>
  </span>{/if}
  {#if open}
    <div class="detail">
      <pre class="trace" class:plain={e.level !== 'ERROR'}>{#each visible as l, i (i)}{#if i === 0}<b>{#each marks(l, terms) as m, j (j)}{#if m.m}<mark>{m.t}</mark>{:else}{m.t}{/if}{/each}</b>{:else}{'\n'}<span class="fr">{#each marks(l, terms) as m, j (j)}{#if m.m}<mark>{m.t}</mark>{:else}{m.t}{/if}{/each}</span>{/if}{/each}</pre>
      {#if lines.length > visible.length}<button class="btn ghost sm" onclick={() => (all = true)}>Show all {lines.length.toLocaleString()} lines</button>{/if}
      {#if e.raw}<details><summary class="muted" style="cursor:pointer;font-size:var(--fs-xs);font-family:var(--sans)">Original JSON line</summary><pre class="trace raw plain">{e.raw}</pre></details>{/if}
      <div class="kvl">
        <span>replica <b>{e.replica}</b></span><span>node <b>{e.node}</b></span><span>container <b>{short(e.source)}</b></span>
        <span>stream <b>{e.stream}</b></span><span>time <b>{new Date(e.ts / 1000).toISOString()}</b></span>
      </div>
    </div>
  {/if}
</div>
