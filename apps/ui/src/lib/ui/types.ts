// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

/** One choice of a Segmented control or a Select. */
export interface Option<V> {
  value: V;
  label: string;
  disabled?: boolean;
}

/** One entry of a Menu: an item or a separator. */
export type MenuEntry =
  | {
      label: string;
      /** Shortcut shown right-aligned, such as `F2` or `Delete`. */
      shortcut?: string;
      disabled?: boolean;
      danger?: boolean;
      onselect: () => void;
    }
  | { separator: true };
