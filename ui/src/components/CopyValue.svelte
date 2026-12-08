<script lang="ts">
  // A long value (an image with its digest, an ID) on one line: cut to the space
  // it has, the whole value on hover, and a button that copies all of it.
  import { app } from '../lib/state.svelte'
  import Icon from './Icon.svelte'

  let { value, shown = value, label }: {
    value: string
    /** What to show, when it differs from what is copied (such as a short ID). */
    shown?: string
    /** Names the value for the copy button, such as "image". */
    label: string
  } = $props()
</script>

<span class="copyvalue">
  <span class="v" title={value}>{shown}</span>
  <button class="ib xs hit" title="Copy {label}" aria-label="Copy {label}" onclick={() => app.copy(value, `Copied the ${label}.`)}><Icon name="copy" size={12} /></button>
</span>

<style>
  .copyvalue { display: flex; align-items: center; gap: 4px; min-width: 0; }
  .v { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; word-break: normal; }
</style>
