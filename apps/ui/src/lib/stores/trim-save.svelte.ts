// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Saving the open clip's trim into its file for good, or as a new clip (ui-spec 6.3, D-65): what
// the card needs to know, and the save itself. While it runs the edits are locked like during
// an export, and nothing can be exported or shared.

import { backend, BackendError, type TrimPlan } from '../api';
import { saveBlocked } from '../trim-save';
import { batchExport } from './batch-export.svelte';
import { cards } from './cards.svelte';
import { editor } from './editor.svelte';
import { exportPanel } from './export.svelte';
import { library } from './library.svelte';

class TrimSave {
  /** What the save would keep; null until known. */
  plan: TrimPlan | null = $state.raw(null);
  /** Start of the trim the plan is for. */
  inS = $state(0);
  error: string | null = $state(null);
  /** Which of the two is running. */
  running: 'replace' | 'new' | null = $state(null);

  private gen = 0;

  /** Why the trim cannot be saved now, or null. */
  get blocked(): string | null {
    return saveBlocked({
      canTrim: editor.open?.can_trim ?? false,
      trimmed: editor.model.trim !== null,
      busy: this.running !== null || exportPanel.busy || batchExport.busy,
    });
  }

  /** The Save… button and Ctrl+S: the card opens, or the header says why it does not. */
  ask(): void {
    const open = editor.open;
    if (!open) return;
    const why = this.blocked;
    const trim = editor.model.trim;
    if (why || !trim) {
      editor.status = { text: why ?? '', tone: 'warn', transient: true };
      return;
    }
    const gen = ++this.gen;
    this.plan = null;
    this.error = null;
    this.inS = trim.in_s;
    cards.show('save-trim');
    backend.clipTrimPlan(open.clip.path, trim).then(
      (p) => {
        if (gen === this.gen) this.plan = p;
      },
      (e: unknown) => {
        if (gen === this.gen) this.error = BackendError.from(e).message;
      },
    );
  }

  /** Saves the trim: over the clip (`asNew` false) or as a clip of its own. */
  async save(asNew: boolean): Promise<void> {
    const open = editor.open;
    const trim = editor.model.trim;
    if (!open || !trim || this.blocked || !this.plan?.changes) return;
    const path = open.clip.path;
    this.running = asNew ? 'new' : 'replace';
    this.error = null;
    editor.exportLocked = true;
    editor.savingTrim = true;
    try {
      // The volumes the new file keeps are the saved ones.
      await editor.flush();
      const clip = await backend.clipTrimSave(path, trim, asNew);
      backend.uiLog('info', `trim saved: ${clip.file_name} (${clip.duration_s.toFixed(3)} s, new ${asNew})`);
      cards.closed('save-trim');
      if (asNew) void library.refresh();
      else {
        library.replaced(clip);
        if (editor.path === path) await editor.reload();
      }
      if (editor.path === path) {
        editor.status = { text: asNew ? 'Saved as a new clip' : 'Saved', tone: 'ok', transient: true };
      }
    } catch (e) {
      const err = BackendError.from(e);
      backend.uiLog('warn', `clip_trim_save failed: ${err.code}: ${err.message}`);
      this.error = err.message;
      // The card may have been closed meanwhile.
      if (cards.current !== 'save-trim') editor.status = { text: `Not saved: ${err.message}`, tone: 'err' };
    } finally {
      this.running = null;
      editor.exportLocked = false;
      editor.savingTrim = false;
    }
  }
}

export const trimSave = new TrimSave();
