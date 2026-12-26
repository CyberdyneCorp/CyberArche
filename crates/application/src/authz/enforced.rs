//! The relationship graph in place of the local rules (relationship-permissions spec).
//!
//! It learns of a change of access a little after the rows. Until then the lower of both
//! answers counts, so that removed access ends at once.

use super::cache::DecisionCache;
use super::graph::{GraphRules, Item, Memory};
use super::level::Level;
use super::{distinct, rows::LocalRules};
use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::access_changes::AccessChanges;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{TeamspaceId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::Permission;
use std::slice::from_ref;
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct EnforcedGraph {
    pub graph: GraphRules,
    pub local: LocalRules,
    pub changes: Arc<dyn AccessChanges>,
    pub cache: Option<Arc<DecisionCache>>,
}

impl EnforcedGraph {
    pub async fn workspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Level> {
        let local = || self.local.workspace_role(caller, workspace);
        let item = Item::space(workspace, workspace);
        self.space(caller, item, local).await
    }

    pub async fn teamspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Level> {
        let local = || self.local.teamspace_role(caller, workspace, teamspace);
        let item = Item::space(workspace, teamspace);
        self.space(caller, item, local).await
    }

    async fn space(
        &self,
        caller: &CallerContext,
        space: Item,
        local: impl AsyncFnOnce() -> AppResult<Option<Role>>,
    ) -> AppResult<Level> {
        let memory = self.memory();
        let changing = self.changes.changing(from_ref(&space.object)).await?;
        let is_changing = !changing.is_empty();
        let memory = memory.filter(|_| !is_changing);
        let items = from_ref(&space);
        let levels = self
            .graph
            .levels(&caller.user_id, items, &Permission::ALL, memory);
        let level = levels.await?.into_iter().next();
        let level = level.unwrap_or(Level::exactly(None));
        match is_changing {
            true => Ok(level.at_most(local().await?)),
            false => Ok(level),
        }
    }

    /// The level on each folder, in their order.
    pub async fn folders(
        &self,
        caller: &CallerContext,
        folders: &[&Folder],
    ) -> AppResult<Vec<Level>> {
        let local = async |changing: Vec<&Folder>| {
            let folders: Vec<Folder> = changing.into_iter().cloned().collect();
            self.local.folder_roles(caller, &folders).await
        };
        self.levels(caller, folders, &Permission::ALL, local).await
    }

    /// The level on each document without share links, in their order.
    pub async fn documents(
        &self,
        caller: &CallerContext,
        documents: &[&Document],
        wanted: &[Permission],
    ) -> AppResult<Vec<Level>> {
        let local = async |changing: Vec<&Document>| {
            let roles = self.local.document_roles(caller, &changing);
            roles.await
        };
        self.levels(caller, documents, wanted, local).await
    }

    /// `local` gives the roles by the rows on the things that it gets.
    async fn levels<'a, T>(
        &self,
        caller: &CallerContext,
        things: &[&'a T],
        wanted: &[Permission],
        local: impl AsyncFnOnce(Vec<&'a T>) -> AppResult<Vec<Option<Role>>>,
    ) -> AppResult<Vec<Level>>
    where
        Item: From<&'a T>,
    {
        let items: Vec<Item> = things.iter().copied().map(Into::into).collect();
        let memory = self.memory();
        let is_changing = self.changing(&items).await?;
        // An answer about a container counts for the whole list.
        let memory = memory.filter(|_| !is_changing.contains(&true));
        let levels = self.graph.levels(&caller.user_id, &items, wanted, memory);
        let levels = levels.await?;
        let changing = things.iter().zip(&is_changing).filter(|(_, is)| **is);
        let changing: Vec<_> = changing.map(|(thing, _)| *thing).collect();
        if changing.is_empty() {
            return Ok(levels);
        }
        let mut roles = local(changing).await?.into_iter();
        let levels = levels.into_iter().zip(is_changing);
        let lower = |(level, is_changing): (Level, bool)| match is_changing {
            true => level.at_most(roles.next().flatten()),
            false => level,
        };
        Ok(levels.map(lower).collect())
    }

    /// To be taken before the queue is read.
    fn memory(&self) -> Option<Memory<'_>> {
        let cache = self.cache.as_deref()?;
        let began = cache.begin();
        Some(Memory { cache, began })
    }

    /// Whether the graph may not know yet what gives access to each item. This is read
    /// before the graph is asked: a change that is delivered in between would otherwise
    /// be in neither.
    async fn changing(&self, items: &[Item]) -> AppResult<Vec<bool>> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let objects = distinct(items.iter().flat_map(Item::with_containers));
        let changing = self.changes.changing(&objects).await?;
        let is_changing = |item: &Item| item.with_containers().any(|it| changing.contains(&it));
        Ok(items.iter().map(is_changing).collect())
    }
}
