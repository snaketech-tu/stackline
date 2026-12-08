<script lang="ts">
  // Shown in place of a page while the active connection has never answered:
  // what went wrong in plain words, what to try, and the raw error for later.
  import { app } from '../lib/state.svelte'
  import { providerOf } from '../lib/providers'
  import Icon from './Icon.svelte'

  let { error }: { error: string } = $props()

  // The server puts a suggested fix on the line after the error.
  let [raw, ...rest] = $derived(error.split('\n'))
  let hint = $derived(rest.join(' ').trim())
  let local = $derived(!!app.active && providerOf(app.active).onThisComputer)
  let healthy = $derived(app.connections.filter((c) => c.id !== app.activeId && app.states[c.id]?.status === 'connected'))
  let retrying = $state(false)

  async function retry() {
    retrying = true
    try {
      await app.poll()
    } finally {
      retrying = false
    }
  }
</script>

<section class="panel unreachable" role="alert">
  <h2>{local ? 'Docker is not reachable on this computer' : `Cannot reach ${app.active?.name ?? 'this server'}`}</h2>
  <p class="lead">
    {#if hint}{hint}{:else if local}Start Docker Desktop (or the Docker service), and Stackline connects by itself.{:else}Check that the server is up and that <code>ssh</code> to it works in a terminal.{/if}
  </p>
  <div class="acts">
    <button class="btn pri" onclick={retry} disabled={retrying}>{#if retrying}<span class="spinner" style="width:13px;height:13px;border-width:2px"></span>{/if}Try again now</button>
    {#each healthy.slice(0, 2) as c (c.id)}
      <button class="btn" onclick={() => app.select(c.id)}>Switch to {c.name}</button>
    {/each}
    {#if local}
      <button class="btn" onclick={() => (app.drawer = { kind: 'connection', id: null })}><Icon name="plus" size={14} />Add an SSH server</button>
    {:else}
      <button class="btn" onclick={() => app.go('connections')}>Check the connection</button>
    {/if}
  </div>
  <p class="muted retry-note"><span class="spinner"></span>Stackline also retries every few seconds.</p>
  <details>
    <summary>Error details</summary>
    <pre>{raw}</pre>
  </details>
</section>

<style>
  .unreachable { max-width: 720px; padding: 24px; display: grid; gap: 14px; }
  .unreachable h2 { margin: 0; font-size: var(--fs-xl); }
  .lead { margin: 0; color: var(--fg); }
  .acts { display: flex; flex-wrap: wrap; gap: 8px; }
  .retry-note { display: flex; align-items: center; gap: 8px; margin: 0; font-size: var(--fs-sm); }
  details summary { cursor: pointer; color: var(--muted); font-size: var(--fs-sm); }
  pre { white-space: pre-wrap; word-break: break-word; font-size: var(--fs-sm); margin: 8px 0 0; }
</style>
