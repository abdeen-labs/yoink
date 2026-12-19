// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The settings page's search, as reactive state shared through the component context
// (ui-spec 8.1). The page owns one SettingsSearch. Each section, and each group of rows inside
// one (an Audio track), is a scope that adds its own words (the section title, the track name)
// to what its rows are searched by. Each row, and each piece of content that is searched like a
// row (the Replay memory readout, the clip count, the Performance table), is a unit: it
// registers while mounted and is found when every term of the query appears in its scope's words
// or its own (label, help, keywords). A scope is shown while one of its units is found. The
// matching itself is in lib/settings-search.ts.

import { getContext, setContext } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';
import { matchesAll, searchTerms } from '../../lib/settings-search';

const KEY = Symbol('settings-search');

export class SettingsSearch {
  /** The text in the search field. */
  query = $state('');
  readonly terms: string[] = $derived(searchTerms(this.query));
  /** A query with at least one term is filtering the page. */
  readonly active: boolean = $derived(this.terms.length > 0);
  readonly units = new SvelteSet<SearchUnit>();
  /** The units found by the query (none while no query is active). */
  readonly hits: SearchUnit[] = $derived(this.active ? [...this.units].filter((u) => u.matched) : []);

  /** The top scope of a section. */
  section(id: string, title: string): SearchScope {
    return new SearchScope(this, null, id, [title]);
  }
}

export class SearchScope {
  readonly search: SettingsSearch;
  readonly parent: SearchScope | null;
  readonly section: string;
  /** The scope's own words and those of the scopes around it. */
  readonly words: readonly string[];
  /** Shown: no query, or one of its units is found. */
  readonly shown: boolean;

  constructor(search: SettingsSearch, parent: SearchScope | null, section: string, words: readonly string[]) {
    this.search = search;
    this.parent = parent;
    this.section = section;
    this.words = [...(parent?.words ?? []), ...words];
    this.shown = $derived(!search.active || search.hits.some((u) => this.holds(u.scope)));
  }

  /** A scope inside this one (an Audio track), with its own words (the track's name). */
  child(words: readonly string[]): SearchScope {
    return new SearchScope(this.search, this, this.section, words);
  }

  /** Whether `scope` is this one or inside it. */
  holds(scope: SearchScope): boolean {
    for (let s: SearchScope | null = scope; s !== null; s = s.parent) if (s === this) return true;
    return false;
  }
}

export class SearchUnit {
  readonly scope: SearchScope;
  /** Every term appears in the scope's words or the unit's own. */
  readonly matched: boolean;
  /** Shown: no query, or found. */
  readonly shown: boolean;

  constructor(scope: SearchScope, words: () => readonly (string | null | undefined)[]) {
    this.scope = scope;
    this.matched = $derived(matchesAll(scope.search.terms, [...scope.words, ...words()]));
    this.shown = $derived(!scope.search.active || this.matched);
  }
}

/** Makes `scope` the scope of the components below (call during component setup). */
export function provideScope(scope: SearchScope): void {
  setContext(KEY, scope);
}

/**
 * The scope around this component (call during component setup). Outside the settings page
 * (the component gallery) it is the scope of a search of its own that never has a query, so
 * everything is shown.
 */
export function currentScope(): SearchScope {
  return getContext<SearchScope | undefined>(KEY) ?? new SettingsSearch().section('', '');
}

/**
 * Registers a searchable unit of the scope around this component, for as long as the component
 * is mounted (call during component setup), and gives whether it is shown and the terms to mark.
 * `words` is read again whenever what it reads changes (labels of a device list, the clip
 * count).
 */
export function searchUnit(words: () => readonly (string | null | undefined)[]): { readonly shown: boolean; readonly terms: readonly string[] } {
  const scope = currentScope();
  const unit = new SearchUnit(scope, words);
  $effect(() => {
    scope.search.units.add(unit);
    return () => scope.search.units.delete(unit);
  });
  return {
    get shown() {
      return unit.shown;
    },
    get terms() {
      return scope.search.terms;
    },
  };
}
