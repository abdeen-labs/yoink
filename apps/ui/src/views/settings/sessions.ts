// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The programs playing sound now, for `Add app…` (read when its popover opens, never polled).

import { backend } from '../../lib/api';

export async function listSessions(): Promise<{ exe: string; name: string }[]> {
  const list = await backend.request('audio.sessions');
  return list.map((s) => ({ exe: s.exe, name: s.name }));
}
