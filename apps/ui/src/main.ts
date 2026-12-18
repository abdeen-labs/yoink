// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

import './styles/tokens.css';
import './styles/base.css';

import { mount } from 'svelte';
import App from './App.svelte';

const target = document.getElementById('app');
if (!target) throw new Error('missing #app');
mount(App, { target });
