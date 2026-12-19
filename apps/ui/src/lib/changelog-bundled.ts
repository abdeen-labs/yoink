// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The CHANGELOG.md this page was built with (vite.config.ts puts it in at build time), for What's
// new in Settings, About and for the mock backend's update notes.

/** The whole changelog; "" when the build could not read it. */
export const BUNDLED_CHANGELOG: string = typeof __YOINK_CHANGELOG__ === 'string' ? __YOINK_CHANGELOG__ : '';
