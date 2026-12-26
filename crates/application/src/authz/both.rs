//! The local rules and the relationship graph side by side, for telling whether they
//! give the same access (relationship-permissions spec).

use super::graph::{GraphRules, Item};
use super::level::Level;
use super::rows::LocalRules;
use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::access_changes::AccessChanges;
use crate::ports::relationships::Relationships;
use crate::use_cases::access_rows::{AccessRows, canonical_user};
use cyberarche_domain::folders::{Folder, MAX_WALK};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Permission, Relationship, Subject};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Of a list that differs in more places only so many are looked at closely.
const MOST_DIFFERENCES: usize = 100;

pub struct BothRules {
    local: LocalRules,
    graph: GraphRules,
    rows: AccessRows,
    changes: Arc<dyn AccessChanges>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub object: ObjectRef,
    pub local: Option<Role>,
    pub graph: Option<Role>,
    /// The stored roles that reach the object, each with what it is on.
    pub sources: Vec<(Role, ObjectRef)>,
}

/// What a close look at some objects found. What it does not name is the same in both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    pub differences: Vec<Difference>,
    pub unanswered: Vec<ObjectRef>,
    /// They differ, but their access is changing or its change is not delivered yet. Or
    /// they do not exist any more.
    pub unsettled: Vec<ObjectRef>,
}

/// How the graph is asked about several objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    /// As a request for a list does it.
    List,
    Each,
}

/// What an evaluator says of an object when it is asked only for some permissions.
pub(super) fn as_asked(role: Option<Role>, wanted: &[Permission]) -> Option<Role> {
    let given = wanted.iter().map(|permission| permission.role());
    given.filter(|given| Some(*given) <= role).max()
}

type Decided = Vec<(Item, Option<Role>)>;

/// What gives the caller access to each of some objects.
type Suspects = HashMap<ObjectRef, Vec<(Role, ObjectRef)>>;

fn missing(objects: &[ObjectRef], decided: &Decided) -> Vec<ObjectRef> {
    let found: HashSet<_> = decided.iter().map(|(item, _)| &item.object).collect();
    let missing = objects.iter().filter(|object| !found.contains(object));
    missing.cloned().collect()
}

fn suspects(
    decided: &Decided,
    levels: Vec<Level>,
    wanted: &[Permission],
    verdict: &mut Verdict,
) -> Suspects {
    let mut suspects = Suspects::new();
    for ((item, role), level) in decided.iter().zip(levels) {
        match level.role() {
            Err(_) => verdict.unanswered.push(item.object.clone()),
            Ok(graph) if graph == as_asked(*role, wanted) => {}
            Ok(_) if suspects.len() < MOST_DIFFERENCES => {
                suspects.insert(item.object.clone(), Vec::new());
            }
            Ok(_) => {}
        }
    }
    suspects
}

impl BothRules {
    pub fn new(
        rows: AccessRows,
        relationships: Arc<dyn Relationships>,
        changes: Arc<dyn AccessChanges>,
    ) -> Self {
        Self {
            local: LocalRules {
                memberships: rows.memberships.clone(),
                teamspaces: rows.teamspaces.clone(),
                folders: rows.folders.clone(),
            },
            graph: GraphRules {
                relationships,
                memberships: rows.memberships.clone(),
                folders: rows.folders.clone(),
                failures: Arc::default(),
            },
            rows,
            changes,
        }
    }

    pub(crate) fn rows(&self) -> &AccessRows {
        &self.rows
    }

    pub(crate) fn changes(&self) -> &dyn AccessChanges {
        &*self.changes
    }

    pub(crate) fn relationships(&self) -> &dyn Relationships {
        &*self.graph.relationships
    }

    pub(super) fn graph(&self) -> &GraphRules {
        &self.graph
    }

    /// The objects about which the two do not agree right now, or the graph has no answer,
    /// and how many there were. Every object is asked about itself.
    pub async fn disagreements(
        &self,
        caller: &CallerContext,
        objects: &[ObjectRef],
    ) -> AppResult<(usize, Vec<ObjectRef>)> {
        let decided = self.local_roles(caller, objects).await?;
        let wanted = &Permission::ALL;
        let levels = self.ask(caller, &decided, wanted, Way::Each).await?;
        let checked = decided.len();
        let differ = decided.into_iter().zip(levels);
        let differ = differ.filter(|((_, role), level)| *level != Level::exactly(*role));
        Ok((checked, differ.map(|((item, _), _)| item.object).collect()))
    }

    /// Finds where the two differ although nothing is about to change.
    pub async fn look_closely(
        &self,
        caller: &CallerContext,
        objects: &[ObjectRef],
    ) -> AppResult<Verdict> {
        self.settle(caller, objects, &Permission::ALL, Way::Each)
            .await
    }

    /// Changes are queued as they are stored, and leave the queue once the graph has them.
    /// So a difference counts when the local answer is the same before and after, and in
    /// between nothing is queued and then the graph is asked again.
    pub(super) async fn settle(
        &self,
        caller: &CallerContext,
        objects: &[ObjectRef],
        wanted: &[Permission],
        way: Way,
    ) -> AppResult<Verdict> {
        let before = self.local_roles(caller, objects).await?;
        let levels = self.ask(caller, &before, wanted, way).await?;
        let mut verdict = Verdict {
            unsettled: missing(objects, &before),
            ..Verdict::default()
        };
        let mut suspects = suspects(&before, levels, wanted, &mut verdict);
        if suspects.is_empty() {
            return Ok(verdict);
        }
        self.explain(caller, &mut suspects, &mut verdict).await?;
        let levels = self.ask(caller, &before, wanted, way).await?;
        let after = self.local_roles(caller, objects).await?;
        let after = after.into_iter().map(|(item, role)| (item.object, role));
        let after: HashMap<_, _> = after.collect();
        for ((item, role), level) in before.into_iter().zip(levels) {
            let Some(sources) = suspects.remove(&item.object) else {
                continue;
            };
            let local = as_asked(role, wanted);
            match level.role() {
                Err(_) => verdict.unanswered.push(item.object),
                Ok(graph) if graph == local => {}
                Ok(_) if after.get(&item.object) != Some(&role) => {
                    verdict.unsettled.push(item.object);
                }
                Ok(graph) => verdict.differences.push(Difference {
                    object: item.object,
                    local,
                    graph,
                    sources,
                }),
            }
        }
        Ok(verdict)
    }

    /// Finds the sources of the suspects, and moves those that something is queued for to
    /// the unsettled ones.
    async fn explain(
        &self,
        caller: &CallerContext,
        suspects: &mut Suspects,
        verdict: &mut Verdict,
    ) -> AppResult<()> {
        // A move queues many objects at once, which need no look at what is above them.
        let objects: Vec<_> = suspects.keys().cloned().collect();
        let mut queued = self.changes.queued(&objects).await?;
        queued.iter().for_each(|object| {
            suspects.remove(object);
        });
        for (object, sources) in &mut *suspects {
            let reached = self.above(object).await?;
            let above: Vec<_> = reached.iter().map(|(above, _)| above.clone()).collect();
            if !self.changes.queued(&above).await?.is_empty() {
                queued.push(object.clone());
            }
            *sources = roles_of(caller, reached);
        }
        suspects.retain(|object, _| !queued.contains(object));
        verdict.unsettled.extend(queued);
        Ok(())
    }

    /// The object and all whose roles count for it, each with the relationships that its
    /// rows call for.
    async fn above(&self, object: &ObjectRef) -> AppResult<Vec<(ObjectRef, Vec<Relationship>)>> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut next = vec![object.clone()];
        while let Some(current) = next.pop().filter(|_| found.len() <= MAX_WALK) {
            if !seen.insert(current.clone()) {
                continue;
            }
            let all = self.rows.relationships(&current).await?;
            // A folder does not pass on the roles of its teamspace.
            let is_passed_on = |parent: &ObjectRef| {
                current == *object
                    || current.kind != ObjectType::Folder
                    || parent.kind == ObjectType::Folder
            };
            let parents = all.iter().filter_map(|known| match &known.subject {
                Subject::Parent(parent) if is_passed_on(parent) => Some(parent.clone()),
                _ => None,
            });
            next.extend(parents);
            found.push((current, all.into_iter().collect()));
        }
        Ok(found)
    }

    async fn ask(
        &self,
        caller: &CallerContext,
        decided: &Decided,
        wanted: &[Permission],
        way: Way,
    ) -> AppResult<Vec<Level>> {
        let items: Vec<_> = decided.iter().map(|(item, _)| item.clone()).collect();
        let user = &caller.user_id;
        match way {
            Way::List => self.graph.levels(user, &items, wanted, None).await,
            Way::Each => Ok(self.graph.levels_of_each(user, &items, wanted).await),
        }
    }

    /// What the local rules give now without share links on those of the objects that
    /// exist in the caller's organization.
    async fn local_roles(
        &self,
        caller: &CallerContext,
        objects: &[ObjectRef],
    ) -> AppResult<Decided> {
        let mut decided = Vec::new();
        for kind in ObjectType::ALL {
            let ids = objects.iter().filter(|object| object.kind == kind);
            let ids: Vec<&str> = ids.map(|object| object.id.as_str()).collect();
            if ids.is_empty() {
                continue;
            }
            decided.extend(match kind {
                ObjectType::Workspace => self.on_workspaces(caller, &ids).await?,
                ObjectType::Teamspace => self.on_teamspaces(caller, &ids).await?,
                ObjectType::Folder => self.on_folders(caller, &ids).await?,
                ObjectType::Document => self.on_documents(caller, &ids).await?,
            });
        }
        Ok(decided)
    }

    async fn on_workspaces(&self, caller: &CallerContext, ids: &[&str]) -> AppResult<Decided> {
        let mut decided = Vec::new();
        for id in ids {
            let id = (*id).into();
            let role = self.local.workspace_role(caller, &id).await?;
            decided.push((Item::space(&id, &id), role));
        }
        Ok(decided)
    }

    async fn on_teamspaces(&self, caller: &CallerContext, ids: &[&str]) -> AppResult<Decided> {
        let mut decided = Vec::new();
        for id in ids {
            let id = (*id).into();
            let teamspace = self.rows.teamspaces.get(&caller.tenant_id, &id).await?;
            if let Some(teamspace) = teamspace {
                let workspace = &teamspace.workspace_id;
                let role = self.local.teamspace_role(caller, workspace, &id).await?;
                decided.push((Item::space(workspace, &id), role));
            }
        }
        Ok(decided)
    }

    async fn on_folders(&self, caller: &CallerContext, ids: &[&str]) -> AppResult<Decided> {
        let wanted: Vec<_> = ids.iter().map(|id| (*id).into()).collect();
        let (tenant, user) = (&caller.tenant_id, &caller.user_id);
        let found = self.rows.folders.with_above(tenant, &wanted, user).await?;
        let found = found.into_iter().map(|granted| granted.folder);
        let folders: Vec<Folder> = found.filter(|it| wanted.contains(&it.id)).collect();
        let roles = self.local.folder_roles(caller, &folders).await?;
        Ok(folders.iter().map(Into::into).zip(roles).collect())
    }

    async fn on_documents(&self, caller: &CallerContext, ids: &[&str]) -> AppResult<Decided> {
        let ids: Vec<_> = ids.iter().map(|id| (*id).into()).collect();
        let documents = self.rows.documents.get_many(&caller.tenant_id, &ids);
        let documents = documents.await?;
        let asked: Vec<_> = documents.iter().collect();
        let roles = self.local.document_roles(caller, &asked).await?;
        Ok(documents.iter().map(Into::into).zip(roles).collect())
    }
}

fn roles_of(
    caller: &CallerContext,
    reached: Vec<(ObjectRef, Vec<Relationship>)>,
) -> Vec<(Role, ObjectRef)> {
    let user = canonical_user(&caller.user_id).unwrap_or_else(|| caller.user_id.clone());
    let all = reached.into_iter().flat_map(|(_, all)| all);
    let roles = all.filter_map(|known| match known.subject {
        Subject::User(role, other) if other == user => Some((role, known.object)),
        _ => None,
    });
    roles.collect()
}
