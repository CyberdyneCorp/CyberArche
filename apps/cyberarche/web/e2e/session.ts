import { readFileSync } from 'node:fs';

import { expect, type Browser, type Page } from '@playwright/test';

import { SESSION_FILE } from './global-setup';

export interface Session {
	access: string;
	refresh: string;
}

export const API = 'http://127.0.0.1:8123';

/** The suite-wide session created by global-setup (one login, no rate limits). */
export function loadSession(): Session {
	return JSON.parse(readFileSync(SESSION_FILE, 'utf8')) as Session;
}

export function authHeaders(session: Session): Record<string, string> {
	return { Authorization: `Bearer ${session.access}` };
}

/** A page of someone signed in through the refresh cookie, and their user id. */
export async function signIn(browser: Browser, email: string, password: string) {
	const context = await browser.newContext();
	const response = await context.request.post('/api/v1/auth/session', {
		data: { email, password }
	});
	expect(response.ok()).toBe(true);
	const { access_token } = await response.json();
	const claims = JSON.parse(Buffer.from(access_token.split('.')[1], 'base64url').toString());
	return { page: await context.newPage(), userId: claims.sub as string };
}

/** Count the CRDT updates a page sends; other frames, such as presence, are fine. */
export function countUpdates(page: Page) {
	const sent = { updates: 0 };
	page.on('websocket', (socket) =>
		socket.on('framesent', ({ payload }) => {
			if (typeof payload !== 'string' && payload[0] === 0x00) sent.updates += 1;
		})
	);
	return sent;
}
