// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The current view. No router: views are switched by this state.

import type { LaunchArgs, LaunchView } from '../api/types';

export type View = LaunchView;

class Nav {
  /** The view on screen. */
  view: View = $state('clips');
  /** The clip open in the editor (view `editor`). */
  clip: string | null = $state(null);

  /** A settings section to show when the settings page opens (storage, general, ...). */
  section: string | null = $state(null);

  /**
   * Asked before the editor is left or shows another clip; returning false keeps it (a running
   * export asks whether to stop it first).
   */
  leaveGuard: (() => boolean) | null = null;

  private mayLeave(): boolean {
    return this.view !== 'editor' || this.leaveGuard === null || this.leaveGuard();
  }

  /** Switches view; section scrolls the settings page to that section. */
  go(view: Exclude<View, 'editor'>, section: string | null = null): void {
    if (!this.mayLeave()) return;
    this.section = view === 'settings' ? section : null;
    this.view = view;
  }

  openEditor(path: string): void {
    if (path !== this.clip && !this.mayLeave()) return;
    this.clip = path;
    this.view = 'editor';
  }

  /** Applies launch arguments (first launch or a forwarded second launch). */
  apply(args: LaunchArgs): void {
    if (args.view === 'editor' && args.clip) this.openEditor(args.clip);
    else if (args.view === 'settings') this.go('settings');
    else this.go('clips');
  }
}

export const nav = new Nav();
