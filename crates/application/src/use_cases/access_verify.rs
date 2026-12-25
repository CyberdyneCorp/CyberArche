//! Compares the local rules and the relationship graph for all stored access
//! (relationship-permissions spec).

use crate::authz::{BothRules, Difference};
use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::repositories::WorkspaceRepository;
use crate::use_cases::access_rows::canonical_user;
use crate::use_cases::access_sync::objects_after;
use cyberarche_domain::ids::{TenantId, UserId, WorkspaceId};
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship, Subject};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;
use uuid::Uuid;

/// Four calls with the five permissions of each object, which run at the same time.
const PAGE: usize = 20;
/// Then something is wrong everywhere, and looking further tells no more.
const MOST_SUSPECTS: usize = 1_000;
const MOST_UNREAD: usize = 100;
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
    /// Pairs of a person and an object in a workspace where they have any access, or in
    /// something elsewhere that they have a role on.
    pub pairs: usize,
    /// Pairs with objects elsewhere in the organization, chosen at random.
    pub pairs_elsewhere: usize,
    pub differences: Vec<(UserId, Difference)>,
    pub unanswered: Vec<(UserId, ObjectRef)>,
    /// They differ, but access to them is changing.
    pub unsettled: Vec<(UserId, ObjectRef)>,
    /// Objects whose relationships could not be read, so people may have been missed.
    pub unread: usize,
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
        is_equal && self.unread == 0 && self.queued == 0 && !self.is_cut_short
    }
}

struct Place {
    workspace: WorkspaceId,
    tenant: TenantId,
}

/// All objects, and who may have access to them by the rows or by the graph.
#[derive(Default)]
struct Everything {
    places: BTreeMap<ObjectRef, Place>,
    /// What each person has a role on.
    roles: BTreeMap<UserId, BTreeSet<ObjectRef>>,
    /// What is directly in an object.
    contents: HashMap<ObjectRef, BTreeSet<ObjectRef>>,
}

impl Everything {
    fn add(&mut self, relationships: BTreeSet<Relationship>) {
        for Relationship { object, subject } in relationships {
            match subject {
                Subject::User(_, user) => self.roles.entry(user).or_default().insert(object),
                Subject::Parent(parent) => self.contents.entry(parent).or_default().insert(object),
            };
        }
    }

    /// The objects in the workspaces where the person has a role on anything, and all that
    /// is in something they have a role on. An item can be in a folder of another
    /// workspace (`db/reports/misplaced_items.sql`).
    fn of(&self, user: &UserId) -> HashSet<&ObjectRef> {
        let mut next: Vec<_> = self.roles.get(user).into_iter().flatten().collect();
        let places = next.iter().filter_map(|object| self.places.get(*object));
        let workspaces: HashSet<_> = places.map(|place| &place.workspace).collect();
        let mut reached = HashSet::new();
        while let Some(object) = next.pop() {
            if reached.insert(object) {
                next.extend(self.contents.get(object).into_iter().flatten());
            }
        }
        let is_theirs = |object: &ObjectRef, place: &Place| {
            workspaces.contains(&place.workspace) || reached.contains(object)
        };
        let theirs = self.places.iter();
        let theirs = theirs.filter(|(object, place)| is_theirs(object, place));
        theirs.map(|(object, _)| object).collect()
    }
}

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
        let mut everything = self.stored().await?;
        result.unread = self.add_graph(&mut everything).await;
        result.objects = everything.places.len();
        let mut suspects = Suspects::new();
        for user in everything.roles.keys() {
            if canonical_user(user).is_none() {
                result.not_accounts.push(user.clone());
                continue;
            }
            result.people += 1;
            self.compare(user, &everything, &mut suspects, &mut result)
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

    async fn stored(&self) -> AppResult<Everything> {
        let mut everything = Everything::default();
        for kind in ObjectType::ALL {
            let mut page = objects_after(self.both.changes(), kind, None).await?;
            while let Some(last) = page.last().cloned() {
                for object in page {
                    // Something that was deleted is in no workspace and left out.
                    if let Some(place) = self.place(&object).await? {
                        everything.add(self.both.rows().relationships(&object).await?);
                        everything.places.insert(object, place);
                    }
                }
                page = objects_after(self.both.changes(), kind, Some(&last.id)).await?;
            }
        }
        Ok(everything)
    }

    /// Adds what the graph has on these objects, which may be more than the rows call for.
    /// Returns how many could not be read.
    async fn add_graph(&self, everything: &mut Everything) -> usize {
        let all = everything.places.keys().cloned().collect();
        let unread = self.read_graph(all, everything).await;
        if unread.is_empty() {
            return 0;
        }
        sleep(SECOND_LOOK).await;
        self.read_graph(unread, everything).await.len()
    }

    /// Reads the objects and what the graph says they are in, which may have no row left.
    /// Returns those that could not be read. After many no other is tried.
    async fn read_graph(
        &self,
        objects: Vec<ObjectRef>,
        everything: &mut Everything,
    ) -> Vec<ObjectRef> {
        let mut seen: HashSet<_> = objects.iter().cloned().collect();
        let mut next = objects;
        let mut unread = Vec::new();
        while let Some(object) = next.pop() {
            if unread.len() >= MOST_UNREAD {
                unread.push(object);
                continue;
            }
            match self.both.relationships().of_object(&object).await {
                Ok(relationships) => {
                    let parents = relationships.iter().filter_map(Relationship::parent_object);
                    next.extend(parents.filter(|it| seen.insert((*it).clone())).cloned());
                    everything.add(relationships);
                }
                Err(error) => {
                    if unread.is_empty() {
                        tracing::warn!(reason = %error, "relationships cannot be read");
                    }
                    unread.push(object);
                }
            }
        }
        unread
    }

    async fn place(&self, object: &ObjectRef) -> AppResult<Option<Place>> {
        let (rows, id) = (self.both.rows(), object.id.as_str());
        let place = match object.kind {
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
        };
        Ok(place.map(|(workspace, tenant)| Place { workspace, tenant }))
    }

    /// Compares one person on everything that is theirs, and on as many objects elsewhere in
    /// those organizations.
    async fn compare(
        &self,
        user: &UserId,
        everything: &Everything,
        suspects: &mut Suspects,
        result: &mut Verification,
    ) -> AppResult<()> {
        let theirs = everything.of(user);
        let tenant_of = |object: &&ObjectRef| everything.places.get(*object).map(|it| &it.tenant);
        let tenants: BTreeSet<_> = theirs.iter().filter_map(tenant_of).collect();
        for tenant in tenants {
            let caller = CallerContext::new(user.clone(), tenant.clone());
            let of_tenant = everything.places.iter();
            let of_tenant = of_tenant.filter(|(_, place)| place.tenant == *tenant);
            let of_tenant = of_tenant.map(|(object, _)| object);
            let (inside, mut elsewhere): (Vec<_>, Vec<_>) =
                of_tenant.partition(|object| theirs.contains(object));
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
