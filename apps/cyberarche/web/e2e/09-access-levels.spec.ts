import { expect, test, type Browser, type Page } from '@playwright/test';

import { API, authHeaders, loadSession } from './session';

/** Two people on one document while the owner changes what the other may do.
 *
 * Needs a second account in the same organization as the first one. */

const EMAIL = process.env.CYBERARCHE_IT_EMAIL ?? '';
const PASSWORD = process.env.CYBERARCHE_IT_PASSWORD ?? '';
const OTHER_EMAIL = process.env.CYBERARCHE_IT_OTHER_EMAIL ?? '';
const OTHER_PASSWORD = process.env.CYBERARCHE_IT_OTHER_PASSWORD ?? '';

test.skip(
	!EMAIL || !PASSWORD || !OTHER_EMAIL || !OTHER_PASSWORD,
	'CYBERARCHE_IT_EMAIL / _PASSWORD and _OTHER_EMAIL / _OTHER_PASSWORD not configured'
);

/** A change of role is told at the next check of the connection, every 20 s. */
const NEXT_CHECK = { timeout: 30_000 };

/** A page of someone signed in through the refresh cookie, and their user id. */
async function signIn(browser: Browser, email: string, password: string) {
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
function countUpdates(page: Page) {
	const sent = { updates: 0 };
	page.on('websocket', (socket) =>
		socket.on('framesent', ({ payload }) => {
			if (typeof payload !== 'string' && payload[0] === 0x00) sent.updates += 1;
		})
	);
	return sent;
}

test('a reader cannot edit, and the editor follows a change of role', async ({
	browser,
	request
}) => {
	test.setTimeout(150_000);
	const headers = authHeaders(loadSession());
	const create = async (path: string, data: Record<string, unknown>) => {
		const response = await request.post(`${API}/api/v1/${path}`, { data, headers });
		expect(response.ok(), path).toBe(true);
		return response.json();
	};
	const workspace = await create('workspaces', { name: 'Access levels E2E' });
	const document = await create('documents', { workspace_id: workspace.id, title: 'Levels' });
	const url = `/w/${workspace.id}/d/${document.id}`;

	const { page: owner } = await signIn(browser, EMAIL, PASSWORD);
	const { page: other, userId } = await signIn(browser, OTHER_EMAIL, OTHER_PASSWORD);
	const grant = (role: string) =>
		create(`documents/${document.id}/grants`, { user_id: userId, role });
	await grant('viewer');

	await owner.goto(url);
	await owner.locator('.editable').first().fill('Written by the owner');
	// A focused field keeps its own text, so leave it to see what others write.
	await owner.getByTestId('doc-title').click();

	const sent = countUpdates(other);
	await other.goto(url);
	const text = other.locator('.editable').first();
	await expect(text).toHaveText('Written by the owner');
	await expect(other.getByTestId('read-only')).toBeVisible();
	await expect(other.getByTestId('doc-title')).not.toBeEditable();
	await expect(other.getByTestId('append-block')).toHaveCount(0);
	await text.click();
	await other.keyboard.type('nope');
	await expect(text).toHaveText('Written by the owner');
	expect(sent.updates).toBe(0);

	await grant('editor');
	await expect(other.getByTestId('append-block')).toBeVisible(NEXT_CHECK);
	await expect(other.getByTestId('doc-title')).toBeEditable();
	await text.fill('Changed by the other');
	await expect(owner.locator('.editable').first()).toHaveText('Changed by the other');

	await grant('viewer');
	await expect(other.getByTestId('read-only')).toBeVisible(NEXT_CHECK);
	await expect(text).toHaveText('Changed by the other');
	await expect(text).toHaveAttribute('contenteditable', 'false');
	await expect(other.getByTestId('unsent-edits')).toHaveCount(0);

	await owner.context().close();
	await other.context().close();
});
