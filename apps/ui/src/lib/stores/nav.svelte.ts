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

  go(view: Exclude<View, 'editor'>): void {
    this.view = view;
  }

  openEditor(path: string): void {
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
