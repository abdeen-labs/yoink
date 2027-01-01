// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Saving the open clip's trim and crop into its file for good, or as a new clip (ui-spec 6.3,
// D-65): what the card needs to know, and the save itself. While it runs the edits are locked
// like during an export, and nothing can be exported or shared. A crop is encoded, so that save
// reports its progress and can be canceled.

import { backend, BackendError, type SavePlan, type SaveProgress } from '../api';
import { saveBlocked, type SaveEdits } from '../clip-save';
import type { Size } from '../crop';
import { batchExport } from './batch-export.svelte';
import { cards } from './cards.svelte';
import { editor } from './editor.svelte';
import { exportPanel } from './export.svelte';
import { library } from './library.svelte';

class ClipSave {
  /** What the card was opened for: the edits, and the size of the picture they are made on. */
  edits: SaveEdits = $state.raw({ trim: null, crop: null });
  size: Size = $state.raw({ width: 0, height: 0 });
  /** What the save would keep; null until known. */
  plan: SavePlan | null = $state.raw(null);
  error: string | null = $state(null);
  /** Which of the two is running. */
  running: 'replace' | 'new' | null = $state(null);
  /** The running save's job and how far it is; null for one that only copies. */
  progress: SaveProgress | null = $state.raw(null);
  /** Cancel was pressed and the save has not ended yet. */
  stopping = $state(false);

  private gen = 0;

  /** Why the edits cannot be saved now, or null. A running save can be looked at. */
  get blocked(): string | null {
    if (this.running) return null;
    return saveBlocked({
      canSave: editor.open?.can_save ?? false,
      edits: editor.model,
      busy: exportPanel.busy || batchExport.busy,
      ffmpeg: !editor.ffmpegMissing,
    });
  }

  /** The Save… button and Ctrl+S: the card opens, or the header says why it does not. */
  ask(): void {
    const open = editor.open;
    if (!open) return;
    if (this.running) {
      cards.show('save-clip');
      return;
    }
    const why = this.blocked;
    if (why) {
      editor.status = { text: why, tone: 'warn', transient: true };
      return;
    }
    editor.end();
    editor.cropping = false;
    const { trim, crop } = editor.model;
    const gen = ++this.gen;
    this.edits = { trim, crop };
    this.size = editor.size;
    this.plan = null;
    this.error = null;
    cards.show('save-clip');
    backend.clipSavePlan(open.clip.path, trim, crop).then(
      (p) => {
        if (gen === this.gen) this.plan = p;
      },
      (e: unknown) => {
        if (gen === this.gen) this.error = BackendError.from(e).message;
      },
    );
  }

  /** Saves the edits: over the clip (`asNew` false) or as a clip of its own. */
  async save(asNew: boolean): Promise<void> {
    const open = editor.open;
    if (!open || this.running || this.blocked || !this.plan?.changes) return;
    const path = open.clip.path;
    const { trim, crop } = this.edits;
    this.running = asNew ? 'new' : 'replace';
    this.error = null;
    this.progress = null;
    this.stopping = false;
    editor.exportLocked = true;
    editor.savingClip = true;
    const off = backend.on('clip.save-progress', (p) => (this.progress = p));
    try {
      // The volumes the new file keeps are the saved ones.
      await editor.flush();
      const clip = await backend.clipSave(path, trim, crop, asNew);
      backend.uiLog('info', `clip saved: ${clip.file_name} (${clip.duration_s.toFixed(3)} s, ${clip.width}x${clip.height}, new ${asNew})`);
      cards.closed('save-clip');
      if (asNew) void library.refresh();
      else {
        library.replaced(clip);
        if (editor.path === path) await editor.reload();
      }
      if (editor.path === path) {
        editor.status = { text: asNew ? 'Saved as new clip' : 'Saved', tone: 'ok', transient: true };
      }
    } catch (e) {
      const err = BackendError.from(e);
      if (err.code !== 'canceled') {
        backend.uiLog('warn', `clip_save failed: ${err.code}: ${err.message}`);
        this.error = err.message;
        // The card may have been closed meanwhile.
        if (cards.current !== 'save-clip') editor.status = { text: `Save failed: ${err.message}`, tone: 'err' };
      }
    } finally {
      off();
      this.running = null;
      this.progress = null;
      editor.exportLocked = false;
      editor.savingClip = false;
    }
  }

  /** Stops a save that encodes: the clip stays as it is. */
  cancel(): void {
    if (!this.progress || this.stopping) return;
    this.stopping = true;
    void backend.exportCancel(this.progress.job).catch(() => {});
  }
}

export const clipSave = new ClipSave();
