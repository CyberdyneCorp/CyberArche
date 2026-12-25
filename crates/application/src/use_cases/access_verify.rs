//! Compares the local rules and the relationship graph for all stored access
//! (relationship-permissions spec).

use crate::authz::{BothRules, Difference};
use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::repositories::WorkspaceRepository;
use crate::use_cases::access_rows::canonical_user;
use crate::use_cases::access_sync::objects_after;
use cyberarche_domain::ids::{TenantId, UserId, WorkspaceId};
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Subject};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;
use uuid::Uuid;

/// Four calls with the five permissions of each object, which run at the same time.
const PAGE: usize = 20;
/// Then something is wrong everywhere, and looking further tells no more.
const MOST_SUSPECTS: usize = 1_000;
const SECOND_LOOK: Duration = Duration::from_secs(3);
/// The relay usually needs a second for a change.
const PATIENCE: usize = 10;

pub struct AccessVerify {
    pub both: BothRules,
    pub workspaces: Arc<dyn WorkspaceRepository>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verification {
    pub people: usize,
    pub objects: usize,
    /// Pairs of a person and an object in a workspace where they have any access.
    pub pairs: usize,
    /// Pairs with objects elsewhere in the organization, chosen at random.
    pub pairs_elsewhere: usize,
    pub differences: Vec<(UserId, Difference)>,
    pub unanswered: Vec<(UserId, ObjectRef)>,
    /// They differ, but access to them is changing.
    pub unsettled: Vec<(UserId, ObjectRef)>,
    /// User ids that the identity service cannot know. They are not compared.
    pub not_accounts: Vec<UserId>,
    /// Objects that are queued. If there are any, nothing was compared.
    pub queued: u64,
    /// It ended early, because too much was different or had no answer.
    pub is_cut_short: bool,
}

impl Verification {
    /// Whether everything was compared and is the same.
    pub fn is_passed(&self) -> bool {
        let is_equal =
            self.differences.is_empty() && self.unanswered.is_empty() && self.unsettled.is_empty();
        is_equal && self.queued == 0 && !self.is_cut_short
    }
}

struct Space {
    tenant: TenantId,
    objects: Vec<ObjectRef>,
    /// Those with any access in it.
    people: BTreeSet<UserId>,
}

type Spaces = BTreeMap<WorkspaceId, Space>;

/// Objects that a person may differ on, by person and organization.
type Suspects = BTreeMap<(UserId, TenantId), Vec<ObjectRef>>;

impl AccessVerify {
    pub async fn run(&self) -> AppResult<Verification> {
        let mut result = Verification {
            queued: self.queued().await?,
            ..Verification::default()
        };
        if result.queued > 0 {
            return Ok(result);
        }
        let spaces = self.spaces().await?;
        let people: BTreeSet<_> = spaces.values().flat_map(|space| &space.people).collect();
        result.objects = spaces.values().map(|space| space.objects.len()).sum();
        let mut suspects = Suspects::new();
        for user in people {
            if canonical_user(user).is_none() {
                result.not_accounts.push(user.clone());
                continue;
            }
            result.people += 1;
            self.compare(user, &spaces, &mut suspects, &mut result)
                .await?;
            if result.is_cut_short {
                break;
            }
        }
        if !suspects.is_empty() {
            sleep(SECOND_LOOK).await;
            self.look_again(suspects, &mut result).await?;
        }
        Ok(result)
    }

    /// Waits a little for the queue to become empty.
    async fn queued(&self) -> AppResult<u64> {
        let mut queued = 0;
        for attempt in 0..PATIENCE {
            if attempt > 0 {
                sleep(Duration::from_secs(1)).await;
            }
            let waiting = self.both.changes().waiting().await?;
            queued = waiting.changes + waiting.again;
            if queued == 0 {
                break;
            }
        }
        Ok(queued)
    }

    async fn spaces(&self) -> AppResult<Spaces> {
        let mut spaces = Spaces::new();
        for kind in ObjectType::ALL {
            let mut page = objects_after(self.both.changes(), kind, None).await?;
            while let Some(last) = page.last().cloned() {
                for object in page {
                    self.add(&mut spaces, object).await?;
                }
                page = objects_after(self.both.changes(), kind, Some(&last.id)).await?;
            }
        }
        Ok(spaces)
    }

    /// Something that was deleted is in no workspace and left out.
    async fn add(&self, spaces: &mut Spaces, object: ObjectRef) -> AppResult<()> {
        let Some((workspace, tenant)) = self.place(&object).await? else {
            return Ok(());
        };
        let all = self.both.rows().relationships(&object).await?;
        let people = all.into_iter().filter_map(|known| match known.subject {
            Subject::User(_, user) => Some(user),
            Subject::Parent(_) => None,
        });
        let space = spaces.entry(workspace).or_insert_with(|| Space {
            tenant,
            objects: Vec::new(),
            people: BTreeSet::new(),
        });
        space.people.extend(people);
        space.objects.push(object);
        Ok(())
    }

    async fn place(&self, object: &ObjectRef) -> AppResult<Option<(WorkspaceId, TenantId)>> {
        let (rows, id) = (self.both.rows(), object.id.as_str());
        Ok(match object.kind {
            ObjectType::Workspace => {
                let found = self.workspaces.get_any_tenant(&id.into()).await?;
                found.map(|it| (it.id, it.tenant_id))
            }
            ObjectType::Teamspace => {
                let found = rows.teamspaces.get_any_tenant(&id.into()).await?;
                found.map(|it| (it.workspace_id, it.tenant_id))
            }
            ObjectType::Folder => {
                let found = rows.folders.get_any_tenant(&id.into()).await?;
                found.map(|it| (it.workspace_id, it.tenant_id))
            }
            ObjectType::Document => {
                let found = rows.documents.get_any_tenant(&id.into()).await?;
                found.map(|it| (it.workspace_id, it.tenant_id))
            }
        })
    }

    /// Compares one person on everything in the workspaces where they have access, and on
    /// as many objects elsewhere in those organizations.
    async fn compare(
        &self,
        user: &UserId,
        spaces: &Spaces,
        suspects: &mut Suspects,
        result: &mut Verification,
    ) -> AppResult<()> {
        let is_theirs = |space: &&Space| space.people.contains(user);
        let theirs: Vec<_> = spaces.values().filter(is_theirs).collect();
        let tenants: BTreeSet<_> = theirs.iter().map(|space| &space.tenant).collect();
        for tenant in tenants {
            let of_tenant = |space: &&Space| space.tenant == *tenant;
            let caller = CallerContext::new(user.clone(), tenant.clone());
            let inside = theirs.iter().copied().filter(of_tenant);
            let inside: Vec<_> = inside.flat_map(|space| &space.objects).collect();
            let elsewhere = spaces.values().filter(of_tenant);
            let elsewhere = elsewhere.filter(|space| !is_theirs(space));
            let mut elsewhere: Vec<_> = elsewhere.flat_map(|space| &space.objects).collect();
            elsewhere.sort_by_cached_key(|_| Uuid::new_v4());
            elsewhere.truncate(inside.len());
            let found = suspects.entry((user.clone(), tenant.clone())).or_default();
            result.pairs += self.compare_all(&caller, inside, found).await?;
            result.pairs_elsewhere += self.compare_all(&caller, elsewhere, found).await?;
        }
        suspects.retain(|_, objects| !objects.is_empty());
        let count: usize = suspects.values().map(Vec::len).sum();
        result.is_cut_short = count >= MOST_SUSPECTS;
        Ok(())
    }

    /// Returns how many objects were compared.
    async fn compare_all(
        &self,
        caller: &CallerContext,
        objects: Vec<&ObjectRef>,
        suspects: &mut Vec<ObjectRef>,
    ) -> AppResult<usize> {
        let mut compared = 0;
        for page in objects.chunks(PAGE) {
            if suspects.len() >= MOST_SUSPECTS {
                break;
            }
            let page: Vec<_> = page.iter().copied().cloned().collect();
            let (count, differ) = self.both.disagreements(caller, &page).await?;
            compared += count;
            suspects.extend(differ);
        }
        Ok(compared)
    }

    async fn look_again(&self, suspects: Suspects, result: &mut Verification) -> AppResult<()> {
        for ((user, tenant), objects) in suspects {
            let caller = CallerContext::new(user.clone(), tenant);
            for page in objects.chunks(PAGE) {
                let verdict = self.both.look_closely(&caller, page).await?;
                let named = |object| (user.clone(), object);
                let differences = verdict.differences.into_iter();
                result
                    .differences
                    .extend(differences.map(|difference| (user.clone(), difference)));
                result
                    .unanswered
                    .extend(verdict.unanswered.into_iter().map(named));
                result
                    .unsettled
                    .extend(verdict.unsettled.into_iter().map(named));
            }
        }
        Ok(())
    }
}
