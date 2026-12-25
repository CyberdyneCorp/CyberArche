//! Access as the relationship graph gives it (relationship-permissions spec).
//!
//! Only for people of the organization that an item is in, which the caller has checked.
//! Without an answer the level stays open, see `Level`.

use super::level::Level;
use crate::error::AppResult;
use crate::ports::folders::FolderRepository;
use crate::ports::relationships::{
    Check, Decision, RelationshipError, RelationshipResult, Relationships,
};
use crate::ports::repositories::MembershipRepository;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, TeamspaceId, UserId};
use cyberarche_domain::relationships::{ObjectRef, Permission};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};

/// The service evaluates the checks of a call one after the other, so a call with more
/// of them takes longer.
const CHECKS_PER_CALL: usize = 25;
const CALLS_AT_ONCE: usize = 4;
/// For all calls that one decision or list needs. The adapter limits each call.
const TIME_LIMIT: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub(super) struct GraphRules {
    pub relationships: Arc<dyn Relationships>,
    pub memberships: Arc<dyn MembershipRepository>,
    pub folders: Arc<dyn FolderRepository>,
}

/// A document or folder, with what can give access to it.
struct Item<'a> {
    object: ObjectRef,
    teamspace: Option<&'a TeamspaceId>,
    /// The folder it is in.
    folder: Option<&'a FolderId>,
    private_owner: Option<&'a UserId>,
}

impl<'a> From<&'a Document> for Item<'a> {
    fn from(document: &'a Document) -> Self {
        Self {
            object: (&document.id).into(),
            teamspace: document.teamspace_id.as_ref(),
            folder: document.folder_id.as_ref(),
            private_owner: document.private_owner(),
        }
    }
}

impl<'a> From<&'a Folder> for Item<'a> {
    fn from(folder: &'a Folder) -> Self {
        Self {
            object: (&folder.id).into(),
            teamspace: folder.teamspace_id.as_ref(),
            folder: folder.parent_folder_id.as_ref(),
            private_owner: folder.private_owner(),
        }
    }
}

impl Item<'_> {
    /// Each of these proves the permission. A folder does not pass on the roles of its
    /// teamspace, so it is asked for what it gives inside.
    fn containers(&self, permission: Permission) -> impl Iterator<Item = Check> {
        let teamspace = self.teamspace.map(|id| Check::on(id, permission));
        let folder = self.folder.map(|id| Check::inside(id, permission));
        teamspace.into_iter().chain(folder)
    }

    fn check(&self, permission: Permission) -> Check {
        Check::on(self.object.clone(), permission)
    }
}

impl GraphRules {
    /// The level on one object, by asking about the object itself.
    pub async fn level(
        &self,
        user: &UserId,
        object: impl Into<ObjectRef>,
        wanted: &[Permission],
    ) -> Level {
        let object = object.into();
        let mut inquiry = Inquiry::new(&self.relationships, user, wanted);
        let checks = wanted.iter().map(|it| Check::on(object.clone(), *it));
        inquiry.ask(checks.collect()).await;
        inquiry.level(|permission| inquiry.answer(&Check::on(object.clone(), permission)))
    }

    /// The level on each document, in their order, as far as the wanted permissions
    /// tell it.
    pub async fn documents(
        &self,
        user: &UserId,
        documents: &[&Document],
        wanted: &[Permission],
    ) -> AppResult<Vec<Level>> {
        if let [document] = documents {
            return Ok(vec![self.level(user, &document.id, wanted).await]);
        }
        let items: Vec<Item> = documents.iter().copied().map(Into::into).collect();
        let mut inquiry = Inquiry::new(&self.relationships, user, wanted);
        let rest = inquiry.ask_containers(&items).await;
        if !rest.is_empty() {
            let ids: Vec<_> = rest
                .iter()
                .map(|item| item.object.id.as_str().into())
                .collect();
            let grants = self.memberships.document_grants(&ids, user).await?;
            let granted = grants.iter().map(|grant| grant.document_id.as_str());
            inquiry.ask_themselves(&rest, &granted.collect()).await;
        }
        Ok(inquiry.levels(&items))
    }

    /// As `documents`.
    pub async fn folders(
        &self,
        user: &UserId,
        folders: &[&Folder],
        wanted: &[Permission],
    ) -> AppResult<Vec<Level>> {
        if let [folder] = folders {
            return Ok(vec![self.level(user, &folder.id, wanted).await]);
        }
        let items: Vec<Item> = folders.iter().copied().map(Into::into).collect();
        let mut inquiry = Inquiry::new(&self.relationships, user, wanted);
        let rest = inquiry.ask_containers(&items).await;
        if !rest.is_empty() {
            let grants = self.folders.grants_for_user(user).await?;
            let granted = grants.iter().map(|grant| grant.folder_id.as_str());
            inquiry.ask_themselves(&rest, &granted.collect()).await;
        }
        Ok(inquiry.levels(&items))
    }
}

/// The questions for one decision or list, and what is known of the answers.
struct Inquiry<'a> {
    relationships: &'a Arc<dyn Relationships>,
    user: &'a UserId,
    wanted: &'a [Permission],
    until: Instant,
    answers: HashMap<Check, Decision>,
    /// Another call would do no better now.
    has_failed: bool,
}

impl<'a> Inquiry<'a> {
    fn new(
        relationships: &'a Arc<dyn Relationships>,
        user: &'a UserId,
        wanted: &'a [Permission],
    ) -> Self {
        Self {
            relationships,
            user,
            wanted,
            until: Instant::now() + TIME_LIMIT,
            answers: HashMap::new(),
            has_failed: false,
        }
    }

    /// Asks what the containers of the items give. Returns the items that they do not
    /// give everything wanted.
    async fn ask_containers<'i>(&mut self, items: &'i [Item<'i>]) -> Vec<&'i Item<'i>> {
        let wanted = self.wanted;
        let checks = items
            .iter()
            .flat_map(|item| wanted.iter().flat_map(|it| item.containers(*it)));
        self.ask(checks.collect()).await;
        let is_settled = |item: &Item| wanted.iter().all(|it| self.is_contained(item, *it));
        items.iter().filter(|item| !is_settled(item)).collect()
    }

    /// Asks about the items that the user owns or has a grant on, by the stored rows. The
    /// others have no relationship of their own to the user.
    async fn ask_themselves(&mut self, items: &[&Item<'_>], granted: &HashSet<&str>) {
        let is_related = |item: &&&Item| {
            item.private_owner == Some(self.user) || granted.contains(item.object.id.as_str())
        };
        let missing = |item: &&Item<'_>| {
            let missing = self.wanted.iter().copied();
            let missing = missing.filter(|it| !self.is_contained(item, *it));
            missing.map(|it| item.check(it)).collect::<Vec<_>>()
        };
        let checks: Vec<_> = items.iter().filter(is_related).flat_map(missing).collect();
        self.ask(checks).await;
    }

    /// Asks everything not asked before, in several calls if needed. What gets no answer
    /// is remembered as such.
    async fn ask(&mut self, checks: Vec<Check>) {
        let mut new = Vec::new();
        for check in checks {
            if !self.answers.contains_key(&check) {
                self.answers.insert(check.clone(), Decision::NoAnswer);
                new.push(check);
            }
        }
        let mut calls = new.chunks(CHECKS_PER_CALL);
        let mut running = JoinSet::new();
        loop {
            while !self.has_failed && running.len() < CALLS_AT_ONCE {
                let Some(call) = calls.next() else { break };
                running.spawn(self.call(call.to_vec()));
            }
            let Some(answered) = running.join_next().await else {
                return;
            };
            let answered = answered
                .unwrap_or_else(|error| Err(RelationshipError::Unavailable(error.to_string())));
            self.record(answered);
        }
    }

    fn call(
        &self,
        checks: Vec<Check>,
    ) -> impl Future<Output = RelationshipResult<Vec<(Check, Decision)>>> + use<> {
        let (relationships, user) = (self.relationships.clone(), self.user.clone());
        let until = self.until;
        async move {
            let answer = timeout_at(until, relationships.check_bulk(&user, &checks)).await;
            let out_of_time = || RelationshipError::Unavailable("the time is up".to_owned());
            let decisions = answer.unwrap_or_else(|_| Err(out_of_time()))?;
            Ok(checks.into_iter().zip(decisions).collect())
        }
    }

    fn record(&mut self, answered: RelationshipResult<Vec<(Check, Decision)>>) {
        match answered {
            Ok(answers) => self.answers.extend(answers),
            Err(error) => {
                self.has_failed = true;
                report(&error);
            }
        }
    }

    fn answer(&self, check: &Check) -> Decision {
        self.answers.get(check).copied().unwrap_or(Decision::Denied)
    }

    fn is_contained(&self, item: &Item, permission: Permission) -> bool {
        let mut containers = item.containers(permission);
        containers.any(|check| self.answer(&check) == Decision::Allowed)
    }

    /// The answer about an item counts for what contains it too, because the graph leads
    /// from one to the other.
    fn decision(&self, item: &Item, permission: Permission) -> Decision {
        if self.is_contained(item, permission) {
            return Decision::Allowed;
        }
        match self.answers.get(&item.check(permission)) {
            Some(answer) => *answer,
            None => {
                let mut containers = item.containers(permission);
                let is_open = containers.any(|check| self.answer(&check) == Decision::NoAnswer);
                match is_open {
                    true => Decision::NoAnswer,
                    false => Decision::Denied,
                }
            }
        }
    }

    fn levels(&self, items: &[Item]) -> Vec<Level> {
        let items = items.iter();
        let levels = items.map(|item| self.level(|permission| self.decision(item, permission)));
        levels.collect()
    }

    fn level(&self, decide: impl Fn(Permission) -> Decision) -> Level {
        let decisions = self.wanted.iter().map(|it| (it.role(), decide(*it)));
        let decisions: Vec<_> = decisions.collect();
        let strongest = |matches: fn(Decision) -> bool| {
            let chosen = decisions.iter().filter(|(_, decision)| matches(*decision));
            chosen.map(|(role, _)| *role).max()
        };
        Level::between(
            strongest(|decision| decision == Decision::Allowed),
            strongest(|decision| decision != Decision::Denied),
        )
    }
}

fn report(error: &RelationshipError) {
    match error {
        RelationshipError::Unavailable(reason) => {
            tracing::warn!(reason, "no decision about access");
        }
        // Somebody has to act: the client, the model or the request is wrong.
        _ => tracing::error!(reason = %error, "access cannot be decided"),
    }
}
