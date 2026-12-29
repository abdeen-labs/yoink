// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// The cards that open over the window (ui-spec 3, Card): reading matter that a button anywhere
// in the window asks for. At most one is open; `shell/Cards.svelte` draws it.

export type CardName = 'fullscreen-fix' | 'whats-new' | 'export-failures' | 'save-trim';

class Cards {
  /** The card that is open, if any. */
  current: CardName | null = $state(null);

  show(name: CardName): void {
    this.current = name;
  }

  /** The card `name` was closed; another card that opened meanwhile stays. */
  closed(name: CardName): void {
    if (this.current === name) this.current = null;
  }
}

export const cards = new Cards();
