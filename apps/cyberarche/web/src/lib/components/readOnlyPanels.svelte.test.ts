import { flushSync, mount, unmount, type Component } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import AgentPanel from './AgentPanel.svelte';
import HistoryModal from './HistoryModal.svelte';

/** Panels beside the document that can write to it. */

vi.mock('$lib/api/snapshots', () => ({
	listSnapshots: vi.fn(async () => [
		{ id: 's1', seq: 1, label: 'Draft', created_at: '2026-01-01T00:00:00Z' }
	])
}));

describe('panels of a document that is read-only', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown>;

	beforeEach(() => {
		target = document.createElement('div');
		document.body.appendChild(target);
	});
	afterEach(() => {
		unmount(instance);
		target.remove();
	});

	const find = (testid: string) => target.querySelector<HTMLElement>(`[data-testid="${testid}"]`);

	async function render(component: unknown, props: Record<string, unknown>) {
		instance = mount(component as Component, { target, props });
		await vi.waitFor(() => {
			flushSync();
			expect(find('history-version') ?? find('agent-panel')).not.toBeNull();
		});
	}

	it.each([true, false])('version history, read-only: %s', async (readOnly) => {
		await render(HistoryModal, { documentId: 'doc-1', readOnly });
		expect(find('history-restore') === null).toBe(readOnly);
		expect((find('history-rename') as HTMLButtonElement).disabled).toBe(readOnly);
		expect(find('history-diff')).not.toBeNull();
	});

	it.each([true, false])('agent panel, read-only: %s', async (readOnly) => {
		const agent = {
			messages: [{ role: 'agent', text: 'answer', blocks: [{ type: 'paragraph' }] }],
			ingest: vi.fn()
		};
		await render(AgentPanel, { agent, readOnly, onclose: vi.fn() });
		for (const testid of ['insert-as-block', 'replace-selection']) {
			expect(find(testid) === null, testid).toBe(readOnly);
		}
		expect(target.querySelector('input[type="file"]') === null).toBe(readOnly);
		expect(find('copy-answer')).not.toBeNull();

		const drop = new Event('drop', { bubbles: true });
		Object.assign(drop, { dataTransfer: { files: [new File(['x'], 'x.csv')] } });
		find('agent-panel')!.dispatchEvent(drop);
		expect(agent.ingest).toHaveBeenCalledTimes(readOnly ? 0 : 1);
	});
});
