<!-- SPDX-License-Identifier: MPL-2.0
     Copyright Abdeen Industries -->
<!-- The editor footer (ui-spec 6.2): selection length, shortcut hints, estimated size. The hints
     are secondary: when the footer is narrow (the export panel open at the minimum window size)
     they drop out, last first, so the centered hints always keep at least 16 px from the
     selection text and from the size. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { formatBytes, formatDurationPrecise } from '../../lib/format';
  import { cropWeight } from '../../lib/crop';
  import { editor } from '../../lib/stores/editor.svelte';
  import Keys from '../../lib/ui/Keys.svelte';
  import { hintsThatFit } from '../../lib/footer-fit';

  const range = $derived(editor.range);
  const selection = $derived(Math.max(0, range.out_s - range.in_s));
  const duration = $derived(editor.duration);
  /** Full quality: the clip's bytes in proportion to the selection, less what a crop leaves out. */
  const estimate = $derived(
    editor.open && duration > 0
      ? formatBytes(((editor.open.clip.bytes * selection) / duration) * cropWeight(editor.model.crop, editor.size))
      : null,
  );

  let footerEl: HTMLElement | undefined = $state();
  let leftEl: HTMLElement | undefined = $state();
  let rightEl: HTMLElement | undefined = $state();
  let hintEls: HTMLElement[] = $state([]);
  /** How many hint groups are shown (from the first). */
  let shown = $state(3);
  /** Natural widths of the hint groups, measured once while all are shown. */
  let widths: number[] = [];

  function fit() {
    if (!footerEl || !leftEl || !rightEl) return;
    if (widths.length === 0) widths = hintEls.map((el) => el.getBoundingClientRect().width);
    const cs = getComputedStyle(footerEl);
    const inner = footerEl.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    shown = hintsThatFit({
      width: inner,
      left: leftEl.getBoundingClientRect().width,
      right: rightEl.getBoundingClientRect().width,
      hints: widths,
      hintGap: parseFloat(cs.getPropertyValue('--ed-hint-gap')) || 0,
      minGap: parseFloat(cs.getPropertyValue('--ed-hint-min-gap')) || 0,
    });
  }

  onMount(() => {
    const ro = new ResizeObserver(() => fit());
    if (footerEl) ro.observe(footerEl);
    if (leftEl) ro.observe(leftEl);
    if (rightEl) ro.observe(rightEl);
    return () => ro.disconnect();
  });
</script>

<footer class="footer small" bind:this={footerEl}>
  <span class="selection" bind:this={leftEl}>
    Selection <span class="value">{formatDurationPrecise(selection)}</span> of
    <span class="value">{formatDurationPrecise(duration)}</span>
  </span>
  <span class="hints" aria-hidden="true">
    <span class={['hint', { gone: shown < 1 }]} bind:this={hintEls[0]}><Keys combo="Space" /> play</span>
    <span class={['hint', { gone: shown < 2 }]} bind:this={hintEls[1]}>· <Keys combo="I" /><Keys combo="O" /> trim</span>
    <span class={['hint', { gone: shown < 3 }]} bind:this={hintEls[2]}>· <Keys combo="←" /><Keys combo="→" /> frame</span>
  </span>
  <span class="estimate" bind:this={rightEl}>
    {#if estimate}<span class="sr-only">Estimated size at full quality</span>≈ <span class="value">{estimate}</span>{/if}
  </span>
</footer>

<style>
  .footer {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    height: var(--ed-footer-h);
    padding: 0 var(--s-16);
    flex: none;
    color: var(--fg-1);
    white-space: nowrap;
  }

  .selection {
    justify-self: start;
  }

  /* Numbers tabular, weight 700. */
  .value {
    color: var(--fg-0);
    font-weight: var(--fw-bold);
    font-variant-numeric: tabular-nums;
  }

  .hints,
  .hint {
    display: inline-flex;
    align-items: center;
    gap: var(--ed-hint-gap);
    color: var(--fg-2);
  }

  .hint.gone {
    display: none;
  }

  .estimate {
    justify-self: end;
  }
</style>
