<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The window controls at the right end of the top bar (ui-spec 4.2, D-49): Minimize, Maximize
     (Restore while maximized) and Close, 32 px circles 4 apart with no fill until hovered. While
     the window is maximized each button's clickable area reaches the window's top edge, and
     Close's also the right edge, so the pointer can be thrown into the corner; the drawn circles
     stay where they are. The maximized state is asked again only when the page is resized. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend } from '../lib/api';
  import Icon from '../lib/ui/Icon.svelte';
  import { tooltip } from '../lib/ui/tooltip-action.svelte';

  interface Props {
    /**
     * Gallery only: a fixed look, maximized or not, with a forced state on every button
     * (`data-state`); the buttons then do nothing.
     */
    demo?: { maximized: boolean; state?: 'hover' | 'active' | 'focus' | undefined } | undefined;
  }

  let { demo }: Props = $props();

  let liveMaximized = $state(false);
  const maximized = $derived(demo ? demo.maximized : liveMaximized);
  const maximizeLabel = $derived(maximized ? 'Restore' : 'Maximize');

  onMount(() => {
    if (demo) return;
    return backend.watchMaximized((m) => (liveMaximized = m));
  });

  function act(action: () => Promise<void>): void {
    if (demo) return;
    void action();
  }
</script>

<div class={['controls', { maximized }]} role="group" aria-label="Window">
  <button
    type="button"
    class="ctrl"
    aria-label="Minimize"
    data-state={demo?.state}
    {@attach tooltip(() => 'Minimize')}
    onclick={() => act(() => backend.windowMinimize())}
  >
    <span class="circle"><Icon name="minimize" /></span>
  </button>
  <button
    type="button"
    class="ctrl"
    aria-label={maximizeLabel}
    data-state={demo?.state}
    {@attach tooltip(() => maximizeLabel)}
    onclick={() => act(() => backend.windowToggleMaximize())}
  >
    <span class="circle"><Icon name={maximized ? 'restore' : 'maximize'} /></span>
  </button>
  <button
    type="button"
    class="ctrl close"
    aria-label="Close"
    data-state={demo?.state}
    {@attach tooltip(() => 'Close')}
    onclick={() => act(() => backend.windowClose())}
  >
    <span class="circle"><Icon name="close" /></span>
  </button>
</div>

<style>
  .controls {
    display: flex;
    align-items: center;
    gap: var(--winctl-gap);
    flex: none;
  }

  /* The button is the clickable area; the circle inside it is what is drawn. */
  .ctrl {
    display: flex;
    align-items: flex-end;
    justify-content: flex-start;
    width: var(--winctl);
    height: var(--winctl);
    padding: 0;
    border: 0;
    border-radius: var(--r-pill);
    background: transparent;
    flex: none;
  }

  .circle {
    display: flex;
    align-items: center;
    justify-content: center;
    width: var(--winctl);
    height: var(--winctl);
    border-radius: var(--r-pill);
    flex: none;
    background: transparent;
    color: var(--fg-1);
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .ctrl:hover .circle,
  .ctrl[data-state~='hover'] .circle {
    background: var(--bg-2);
    color: var(--fg-0);
  }

  .ctrl:active .circle,
  .ctrl[data-state~='active'] .circle {
    background: var(--bg-3);
    color: var(--fg-0);
  }

  .close:hover .circle,
  .close[data-state~='hover'] .circle {
    background: var(--err);
    color: var(--bg-0);
  }

  .close:active .circle,
  .close[data-state~='active'] .circle {
    background: var(--winctl-close-press);
    color: var(--bg-0);
  }

  /* The focus ring goes round the circle, not the (maximized: larger) clickable area. */
  .ctrl:focus-visible,
  .ctrl[data-state~='focus'] {
    outline: none;
  }

  .ctrl:focus-visible .circle,
  .ctrl[data-state~='focus'] .circle {
    outline: var(--focus-width) solid var(--focus-color);
    outline-offset: var(--focus-offset);
  }

  /* Maximized: the clickable area grows up to the window's top edge (and Close's to the right
     edge) by as much as it is pulled back, so the circles do not move. Not animated. */
  .maximized .ctrl {
    height: calc(var(--winctl) + var(--winctl-reach-top));
    margin-top: calc(-1 * var(--winctl-reach-top));
    border-radius: 0;
  }

  .maximized .close {
    width: calc(var(--winctl) + var(--winctl-reach-right));
    margin-right: calc(-1 * var(--winctl-reach-right));
  }
</style>
