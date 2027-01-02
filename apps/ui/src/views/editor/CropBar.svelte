<!-- SPDX-License-Identifier: MPL-2.0
     Copyright Abdeen Industries -->
<!-- The bar of crop mode (ui-spec 6.1), under the picture: the shapes the frame can be held to,
     the size of the crop, Reset and Done. -->
<script lang="ts">
  import { ASPECTS, sizeText, type Aspect } from '../../lib/crop';
  import { editor } from '../../lib/stores/editor.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import FloatingBar from '../clips/FloatingBar.svelte';

  const options = ASPECTS.map((value) => ({ value, label: value === 'free' ? 'Free' : value }));
</script>

<FloatingBar label="Crop">
  <Segmented label="Aspect ratio" {options} value={editor.aspect} onchange={(a: Aspect) => editor.setAspect(a)} />
  <span class="num size" aria-live="polite">{sizeText(editor.frame)}</span>
  <Button variant="ghost" disabled={editor.model.crop === null} onclick={() => editor.clearCrop()}>Reset</Button>
  <Button variant="primary" onclick={() => editor.toggleCropping()}>Done</Button>
</FloatingBar>

<style>
  .size {
    min-width: var(--ed-crop-size-w);
    padding: 0 var(--s-8);
    color: var(--fg-1);
    text-align: center;
    white-space: nowrap;
  }

  /* The narrowest window with the export panel open has no room for it. */
  @container crop-slot (max-width: 560px) {
    .size {
      display: none;
    }
  }
</style>
