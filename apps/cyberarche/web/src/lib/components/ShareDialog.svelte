<script lang="ts">
	import { untrack } from 'svelte';
	import type { DocumentGrant, SharePermission, ShareRole } from '$lib/api/sharing';
	import type { SharingVM } from '$lib/viewmodels/sharing.svelte';
	import { dialogs } from '$lib/viewmodels/dialogs.svelte';
	import { createOrgUsers } from '$lib/viewmodels/orgUsers.svelte';
	import OrgUserPicker from './OrgUserPicker.svelte';

	let { sharing, onclose }: { sharing: SharingVM; onclose: () => void } = $props();

	const ROLES: { value: ShareRole; label: string }[] = [
		{ value: 'editor', label: 'Editor' },
		{ value: 'annotator', label: 'Annotator' },
		{ value: 'commenter', label: 'Commenter' },
		{ value: 'viewer', label: 'Viewer' },
		{ value: 'owner', label: 'Owner' }
	];

	const orgUsers = createOrgUsers();
	// Separate from the picker's list, which shrinks to the current search.
	const directory = createOrgUsers({ loadAll: true });
	const emails = $derived(new Map(directory.users.map((user) => [user.id, user.email])));

	$effect(() => {
		void sharing.loadAccess();
	});
	$effect(() => {
		if (!sharing.canManage) return;
		untrack(() => {
			void orgUsers.load();
			void directory.load();
		});
	});

	let picker = $state<OrgUserPicker | null>(null);
	let inviteTarget = $state<string | null>(null);
	let inviteRole = $state<ShareRole>('editor');
	let linkPermission = $state<SharePermission>('view');
	let copied = $state<string | null>(null);

	async function invite() {
		if (!inviteTarget) return;
		if (await sharing.grant(inviteTarget, inviteRole)) picker?.clear();
	}

	function labelOf(userId: string): string {
		return emails.get(userId) ?? userId;
	}

	async function changeRole(grant: DocumentGrant, event: Event) {
		const select = event.currentTarget as HTMLSelectElement;
		const ok = await sharing.setRole(grant.user_id, select.value as ShareRole);
		if (ok) return;
		// A rejected change leaves the role as it was, so Svelte won't rewrite
		// the select — restore the DOM value by hand.
		const current = sharing.grants.find((g) => g.user_id === grant.user_id);
		if (current) select.value = current.role;
	}

	async function confirmRemove(userId: string) {
		const ok = await dialogs.confirm({
			title: 'Remove access',
			message: `Remove the access given to ${labelOf(userId)} on this document? Any access they have through a teamspace or a link stays.`,
			confirmLabel: 'Remove',
			danger: true
		});
		if (ok) await sharing.removeGrant(userId);
	}

	function onKeydown(event: KeyboardEvent) {
		// While the confirmation is open, Escape belongs to it.
		if (event.key !== 'Escape' || event.defaultPrevented || dialogs.current) return;
		onclose();
	}

	async function copy(url: string, id: string) {
		await navigator.clipboard.writeText(url);
		copied = id;
		setTimeout(() => (copied = null), 1500);
	}
</script>

<svelte:window onkeydown={onKeydown} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={onclose}>
	<div
		class="dialog"
		role="dialog"
		aria-label="Share"
		data-testid="share-dialog"
		onclick={(event) => event.stopPropagation()}
	>
		<header>
			<h2>Share</h2>
			<button class="close" aria-label="Close" onclick={onclose}>✕</button>
		</header>

		{#if sharing.canManage}
			<section>
				<h3>Invite to this document</h3>
				<p class="hint" data-testid="invite-scope">
					The invitation covers this document only. To add people to the whole workspace, use
					Settings › Members.
				</p>
				<form
					class="row"
					onsubmit={async (event) => {
						event.preventDefault();
						await invite();
					}}
				>
					<OrgUserPicker
						bind:this={picker}
						{orgUsers}
						testid="invite-user"
						onselect={(userId) => (inviteTarget = userId)}
					/>
					<select
						class="input"
						aria-label="Role for the invited person"
						bind:value={inviteRole}
						data-testid="invite-role"
					>
						{#each ROLES as role (role.value)}
							<option value={role.value}>{role.label}</option>
						{/each}
					</select>
					<button
						class="btn btn-primary"
						type="submit"
						disabled={!inviteTarget || sharing.busy}>Invite</button
					>
				</form>
				{#if sharing.invited}
					<p class="ok" role="status" data-testid="invite-ok">
						Invited {labelOf(sharing.invited)}
					</p>
				{/if}
			</section>

			<section>
				<h3>People with access</h3>
				<p class="hint">
					People given access to this document directly. Access through a teamspace or a link is not
					listed here.
				</p>
				<p class="hint" data-testid="strongest-wins">
					The strongest access counts: a lower role here does not reduce what someone has from
					elsewhere.
				</p>
				<ul class="grants">
					{#each sharing.grants as grant (grant.user_id)}
						<li class="grant-row" data-testid="document-grant">
							<span class="who" title={labelOf(grant.user_id)}>{labelOf(grant.user_id)}</span>
							<select
								class="input grant-role"
								aria-label={`Role for ${labelOf(grant.user_id)}`}
								value={grant.role}
								disabled={sharing.busy}
								data-testid="grant-role"
								onchange={(event) => changeRole(grant, event)}
							>
								{#each ROLES as role (role.value)}
									<option value={role.value}>{role.label}</option>
								{/each}
							</select>
							<button
								class="mini danger"
								aria-label={`Remove access for ${labelOf(grant.user_id)}`}
								disabled={sharing.busy}
								data-testid="grant-remove"
								onclick={() => confirmRemove(grant.user_id)}>Remove</button
							>
						</li>
					{:else}
						<li class="hint" data-testid="no-grants">Nobody has been given access directly yet.</li>
					{/each}
				</ul>
			</section>

			<section>
				<h3>Anyone in your organization with the link</h3>
				<p class="hint" data-testid="link-scope">
					Revoking a link removes the access it gave, including for people who already opened it.
				</p>
				<div class="row">
					<select
						class="input"
						aria-label="Link permission"
						bind:value={linkPermission}
						data-testid="link-permission"
					>
						<option value="view">Can view</option>
						<option value="comment">Can comment</option>
						<option value="edit">Can edit</option>
					</select>
					<button
						class="btn btn-secondary"
						data-testid="create-link"
						onclick={() => sharing.createLink(linkPermission)}>Create link</button
					>
				</div>
				{#each sharing.links as link (link.id)}
					<div class="link-row" class:revoked={link.revoked} data-testid="share-link">
						<span class="chip">{link.permission}</span>
						<code class="url">{sharing.linkUrl(link)}</code>
						{#if link.revoked}
							<span class="chip">revoked</span>
						{:else}
							<button class="mini" onclick={() => copy(sharing.linkUrl(link), link.id)}>
								{copied === link.id ? 'Copied ✓' : 'Copy'}
							</button>
							<button
								class="mini danger"
								data-testid="revoke-link"
								onclick={() => sharing.revokeLink(link.id)}>Revoke</button
							>
						{/if}
					</div>
				{/each}
			</section>
		{:else if sharing.canManage === false}
			<p class="hint" data-testid="owner-only">
				Only an owner of this document can see and change who has access. Ask the owner to share it
				or to change your role.
			</p>
		{:else if !sharing.error}
			<p class="hint">Loading access…</p>
		{/if}

		{#if sharing.error}
			<p class="error" role="alert">{sharing.error}</p>
		{/if}
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		background: rgba(20, 16, 10, 0.35);
		display: grid;
		place-items: center;
		z-index: 80;
	}
	.dialog {
		width: 460px;
		background: var(--bg1);
		border-radius: var(--r-dialog);
		box-shadow: var(--sh3);
		padding: 18px 20px;
		max-height: calc(100vh - 32px);
		overflow-y: auto;
	}
	header {
		display: flex;
		justify-content: space-between;
		align-items: center;
	}
	h2 {
		margin: 0;
		font-size: 16px;
	}
	.close {
		color: var(--tx3);
	}
	section {
		margin-top: 14px;
	}
	h3 {
		margin: 0 0 8px;
		font-size: 10.5px;
		text-transform: uppercase;
		letter-spacing: 0.08em;
		color: var(--tx3);
	}
	.row {
		display: flex;
		align-items: flex-start;
		gap: 6px;
	}
	.hint {
		margin: 0 0 8px;
		font-size: 12px;
		color: var(--tx3);
	}
	.grants {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.grant-row {
		display: flex;
		align-items: center;
		gap: 8px;
		margin-top: 8px;
	}
	.who {
		flex: 1;
		font-size: 12.5px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.grant-role {
		width: auto;
	}
	.ok {
		color: var(--ok);
		margin: 6px 0 0;
	}
	.link-row {
		display: flex;
		align-items: center;
		gap: 8px;
		margin-top: 8px;
	}
	.link-row.revoked {
		opacity: 0.55;
	}
	.url {
		flex: 1;
		font-size: 11px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--tx2);
	}
	.mini {
		font-size: 11px;
		color: var(--acc-strong);
	}
	.mini.danger {
		color: var(--rose);
	}
	.error {
		color: var(--rose);
	}
</style>
