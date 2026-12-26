//! Every use case wired to in-memory adapters.

use crate::followed_graph::FollowedGraph;
use cyberarche_application::AppResult;
use cyberarche_application::authz::AccessControl;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::*;
use cyberarche_application::ports::crdt::CrdtEngine;
use cyberarche_application::ports::identity::{Directory, DirectoryUser};
use cyberarche_application::ports::repositories::MembershipRepository;
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::access_list::AccessListUseCases;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::agent::AgentUseCases;
use cyberarche_application::use_cases::agent_persona::AgentPersonaUseCases;
use cyberarche_application::use_cases::annotations::AnnotationUseCases;
use cyberarche_application::use_cases::collections::CollectionUseCases;
use cyberarche_application::use_cases::connectors::ConnectorUseCases;
use cyberarche_application::use_cases::document_import::ImportUseCases;
use cyberarche_application::use_cases::documents::{CreateDocument, DocumentUseCases};
use cyberarche_application::use_cases::files::{FileReferences, FileUseCases};
use cyberarche_application::use_cases::folder_sharing::FolderSharingUseCases;
use cyberarche_application::use_cases::folders::FolderUseCases;
use cyberarche_application::use_cases::google_workspace::GoogleWorkspaceUseCases;
use cyberarche_application::use_cases::knowledge::KnowledgeUseCases;
use cyberarche_application::use_cases::links::LinksUseCases;
use cyberarche_application::use_cases::meeting_notes::MeetingNotesUseCases;
use cyberarche_application::use_cases::members::WorkspaceMemberUseCases;
use cyberarche_application::use_cases::notifications::{
    NotificationDispatcher, NotificationUseCases,
};
use cyberarche_application::use_cases::org_directory::OrgDirectoryUseCases;
use cyberarche_application::use_cases::placement::Placement;
use cyberarche_application::use_cases::realtime::RealtimeUseCases;
use cyberarche_application::use_cases::scheduled_agents::ScheduledAgentUseCases;
use cyberarche_application::use_cases::search::SearchUseCases;
use cyberarche_application::use_cases::sharing::SharingUseCases;
use cyberarche_application::use_cases::skills::AgentSkillUseCases;
use cyberarche_application::use_cases::snapshots::SnapshotUseCases;
use cyberarche_application::use_cases::teamspaces::{FavoriteUseCases, TeamspaceUseCases};
use cyberarche_application::use_cases::templates::TemplateUseCases;
use cyberarche_application::use_cases::workspace_chat::WorkspaceChatUseCases;
use cyberarche_application::use_cases::workspaces::WorkspaceUseCases;
use cyberarche_crdt::YrsEngine;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, TeamspaceId, WorkspaceId};
use cyberarche_domain::memberships::{Role, WorkspaceMembership};
use cyberarche_domain::relationships::Permission;
use cyberarche_domain::teamspaces::Teamspace;
use cyberarche_domain::workspaces::Workspace;
use cyberarche_extraction::LocalFileExtractor;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// Asserts that a use case failed with the given `DomainError` variant.
macro_rules! assert_fails {
    ($result:expr, $variant:ident) => {{
        let result = $result;
        assert!(
            matches!(
                result.as_ref().err().and_then(|error| error.domain()),
                Some(cyberarche_domain::DomainError::$variant(_))
            ),
            "expected {}, got {result:?}",
            stringify!($variant)
        );
    }};
}
pub(crate) use assert_fails;

pub fn caller(user: &str, tenant: &str) -> CallerContext {
    CallerContext::new(user, tenant)
}

pub fn alice() -> CallerContext {
    caller("alice", "acme")
}

pub fn bob() -> CallerContext {
    caller("bob", "acme")
}

pub fn carol() -> CallerContext {
    caller("carol", "acme")
}

pub fn bob_other_tenant() -> CallerContext {
    caller("bob", "globex")
}

/// An active user, as the directory lists them.
pub fn person(id: &str) -> DirectoryUser {
    DirectoryUser {
        id: id.to_owned(),
        email: None,
        avatar_url: None,
        is_active: true,
    }
}

/// Whether the relationship graph decides about access in this test program.
pub const IS_OVER_THE_GRAPH: bool = matches!(
    env!("CARGO_CRATE_NAME").as_bytes(),
    b"use_cases_over_the_graph"
);

fn followed_graph(
    workspaces: &Arc<MemoryWorkspaces>,
    teamspaces: &Arc<MemoryTeamspaces>,
    folders: &Arc<MemoryFolders>,
    documents: &Arc<MemoryDocuments>,
    memberships: &Arc<MemoryMemberships>,
    clock: &Arc<FixedClock>,
) -> (FollowedGraph, Arc<MemoryAccessChanges>) {
    let rows = AccessRows {
        memberships: memberships.clone(),
        teamspaces: teamspaces.clone(),
        folders: folders.clone(),
        documents: documents.clone(),
    };
    let changes = Arc::new(MemoryAccessChanges::of(
        workspaces.clone(),
        teamspaces.clone(),
        folders.clone(),
        documents.clone(),
    ));
    let graph = FollowedGraph::new(rows, changes.clone(), clock.clone());
    (graph, changes)
}

pub struct World {
    /// Decides about access if it is there.
    pub graph: Option<Arc<FollowedGraph>>,
    pub clock: Arc<FixedClock>,
    pub memberships: Arc<MemoryMemberships>,
    pub document_rows: Arc<MemoryDocuments>,
    pub folder_rows: Arc<MemoryFolders>,
    pub snapshot_rows: Arc<MemorySnapshots>,
    pub update_log: Arc<MemoryUpdateLog>,
    pub llm: Arc<ScriptedLlm>,
    pub rag: Arc<MemoryRag>,
    pub blobs: Arc<MemoryBlobs>,
    pub queue: Arc<MemoryQueue>,
    pub mcp: Arc<ScriptedMcpClient>,
    pub connector_rows: Arc<MemoryConnectors>,
    pub google_port: Arc<ScriptedGoogle>,
    pub google_rows: Arc<MemoryGoogleConnections>,
    pub images: Arc<ScriptedImages>,
    pub code: Arc<ScriptedCode>,
    pub meetings: Arc<ScriptedMeetings>,
    pub web_media: Arc<ScriptedWebMedia>,
    pub instruction_rows: Arc<MemoryCustomInstructions>,
    pub scheduled_rows: Arc<MemoryScheduledAgents>,
    pub workspaces: WorkspaceUseCases,
    pub members: WorkspaceMemberUseCases,
    pub documents: Arc<DocumentUseCases>,
    pub folders: FolderUseCases,
    pub files: FileUseCases,
    pub folder_sharing: FolderSharingUseCases,
    pub access_list: AccessListUseCases,
    pub teamspaces: TeamspaceUseCases,
    pub favorites: FavoriteUseCases,
    pub sharing: SharingUseCases,
    pub annotations: AnnotationUseCases,
    pub notifications: NotificationUseCases,
    pub realtime: Arc<RealtimeUseCases>,
    pub snapshots: SnapshotUseCases,
    pub links: LinksUseCases,
    pub search: Arc<SearchUseCases>,
    pub templates: TemplateUseCases,
    pub collections: Arc<CollectionUseCases>,
    pub knowledge: Arc<KnowledgeUseCases>,
    pub connectors: Arc<ConnectorUseCases>,
    pub google: Arc<GoogleWorkspaceUseCases>,
    pub persona: Arc<AgentPersonaUseCases>,
    pub skills: AgentSkillUseCases,
    pub agent: Arc<AgentUseCases>,
    pub scheduled_agents: ScheduledAgentUseCases,
    pub meeting_notes: MeetingNotesUseCases,
    pub workspace_chat: WorkspaceChatUseCases,
    pub document_import: ImportUseCases,
}

impl Default for World {
    fn default() -> Self {
        Self::with_users(["alice", "bob", "carol"].map(person).into())
    }
}

impl World {
    pub fn with_users(users: Vec<DirectoryUser>) -> Self {
        let users = HashMap::from([("acme".to_owned(), users)]);
        Self::with_directory(Arc::new(MemoryDirectory(users)))
    }

    pub fn with_directory(directory: Arc<dyn Directory>) -> Self {
        Self::new(directory, IS_OVER_THE_GRAPH)
    }

    /// Access is decided by the relationship graph in both test programs.
    pub fn over_the_graph() -> Self {
        Self::new(Arc::<MemoryDirectory>::default(), true)
    }

    /// See `FollowedGraph::stop_answering`.
    pub fn stop_answering(&self, permissions: &[Permission]) {
        let graph = self.graph.as_ref().unwrap();
        graph.stop_answering(permissions);
    }

    fn new(directory: Arc<dyn Directory>, is_over_the_graph: bool) -> Self {
        let clock = Arc::new(FixedClock::default());
        let ids = Arc::new(SequentialIds::default());
        let workspaces = Arc::new(MemoryWorkspaces::default());
        let workspace_rows = workspaces.clone();
        let memberships = Arc::new(MemoryMemberships::default());
        let documents = Arc::new(MemoryDocuments::default());
        let folders = Arc::new(MemoryFolders::of(documents.clone()));
        let teamspaces = Arc::new(MemoryTeamspaces::default());
        let notifications = Arc::new(MemoryNotifications::default());
        let share_links = Arc::new(MemoryShareLinks::default());
        let access = AccessControl::new(
            memberships.clone(),
            teamspaces.clone(),
            share_links.clone(),
            folders.clone(),
            clock.clone(),
        );
        let graph = is_over_the_graph.then(|| {
            let (graph, changes) = followed_graph(
                &workspaces,
                &teamspaces,
                &folders,
                &documents,
                &memberships,
                &clock,
            );
            (Arc::new(graph), changes)
        });
        let access = match &graph {
            Some((graph, changes)) => access.decided_by(graph.clone(), changes.clone()),
            None => access,
        };
        let graph = graph.map(|(graph, _)| graph);
        let snapshots = Arc::new(MemorySnapshots::default());
        let update_log = Arc::new(MemoryUpdateLog::new(clock.clone()));
        let llm = Arc::new(ScriptedLlm::default());
        let rag = Arc::new(MemoryRag::default());
        let blobs = Arc::new(MemoryBlobs::default());
        let queue = Arc::new(MemoryQueue::default());
        let mcp = Arc::new(ScriptedMcpClient::default());
        let connector_rows = Arc::new(MemoryConnectors::default());
        let google_port = Arc::new(ScriptedGoogle::default());
        let google_rows = Arc::new(MemoryGoogleConnections::default());
        let realtime = Arc::new(RealtimeUseCases {
            documents: documents.clone(),
            update_log: update_log.clone(),
            engine: Arc::new(YrsEngine),
            access: access.clone(),
            snapshots: snapshots.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
            bus: Arc::new(MemoryBus::default()),
        });
        let placement = Placement {
            documents: documents.clone(),
            folders: folders.clone(),
            teamspaces: teamspaces.clone(),
            access: access.clone(),
        };
        let document_cases = Arc::new(DocumentUseCases {
            documents: documents.clone(),
            access: access.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
            teamspaces: teamspaces.clone(),
            folders: folders.clone(),
            workspaces: workspaces.clone(),
            placement: placement.clone(),
        });
        let knowledge = Arc::new(KnowledgeUseCases {
            workspaces: workspaces.clone(),
            ingestions: Arc::new(MemoryIngestions::default()),
            rag: rag.clone(),
            access: access.clone(),
            clock: clock.clone(),
            blobs: blobs.clone(),
            queue: Some(queue.clone()),
        });
        let connectors = Arc::new(ConnectorUseCases {
            connectors: connector_rows.clone(),
            client: mcp.clone(),
            secrets: Arc::new(NaiveSecretBox),
            access: access.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
        });
        let google = Arc::new(GoogleWorkspaceUseCases {
            connections: google_rows.clone(),
            google: google_port.clone(),
            secrets: Arc::new(NaiveSecretBox),
            access: access.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
        });
        let search = Arc::new(SearchUseCases {
            documents: documents.clone(),
            realtime: realtime.clone(),
            access: access.clone(),
        });
        let dispatcher = Arc::new(NotificationDispatcher {
            notifications: notifications.clone(),
            preferences: Arc::new(MemoryPreferences::default()),
            channels: Vec::new(),
        });
        let collections = Arc::new(CollectionUseCases {
            collections: Arc::new(MemoryCollections::default()),
            document_rows: documents.clone(),
            documents: document_cases.clone(),
            access: access.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
        });
        let images = Arc::new(ScriptedImages::default());
        let code = Arc::new(ScriptedCode::default());
        let meetings = Arc::new(ScriptedMeetings::default());
        let web_media = Arc::new(ScriptedWebMedia::default());
        let instruction_rows = Arc::new(MemoryCustomInstructions::default());
        let scheduled_rows = Arc::new(MemoryScheduledAgents::default());
        let persona = Arc::new(AgentPersonaUseCases {
            instructions: instruction_rows.clone(),
            memories: Arc::new(MemoryAgentMemories::default()),
            access: access.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
        });
        let agent = Arc::new(AgentUseCases {
            llm: llm.clone(),
            documents: documents.clone(),
            realtime: realtime.clone(),
            knowledge: knowledge.clone(),
            runs: Arc::new(MemoryAgentRuns::default()),
            extractor: Arc::new(LocalFileExtractor),
            engine: Arc::new(YrsEngine),
            access: access.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
            blobs: blobs.clone(),
            model_name: "scripted".to_owned(),
            connectors: Some(connectors.clone()),
            images: Some(images.clone()),
            code: Some(code.clone()),
            meetings: Some(meetings.clone()),
            web_media: Some(web_media.clone()),
            persona: Some(persona.clone()),
            google: Some(google.clone()),
        });
        Self {
            graph,
            skills: AgentSkillUseCases {
                skills: Arc::new(MemoryAgentSkills::default()),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            },
            scheduled_agents: ScheduledAgentUseCases {
                tasks: scheduled_rows.clone(),
                agent: agent.clone(),
                documents: document_cases.clone(),
                notifications: dispatcher.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            },
            meeting_notes: MeetingNotesUseCases {
                meetings: Some(meetings.clone()),
                llm: llm.clone(),
                documents: document_cases.clone(),
                agent: agent.clone(),
                ids: ids.clone(),
            },
            workspace_chat: WorkspaceChatUseCases {
                llm: llm.clone(),
                rag: rag.clone(),
                workspaces: workspaces.clone(),
                search: search.clone(),
                access: access.clone(),
                persona: persona.clone(),
            },
            document_import: ImportUseCases {
                documents: document_cases.clone(),
                agent: agent.clone(),
                extractor: Arc::new(LocalFileExtractor),
                collections: collections.clone(),
                ids: ids.clone(),
            },
            persona,
            agent,
            snapshots: SnapshotUseCases {
                snapshots: snapshots.clone(),
                documents: documents.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                realtime: realtime.clone(),
            },
            links: LinksUseCases {
                documents: documents.clone(),
                realtime: realtime.clone(),
                access: access.clone(),
                llm: llm.clone(),
                inferred: Arc::new(MemoryInferredLinks::default()),
                clock: clock.clone(),
            },
            search,
            templates: TemplateUseCases {
                templates: Arc::new(MemoryTemplates::default()),
                documents: document_cases.clone(),
                realtime: realtime.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            },
            knowledge,
            connectors,
            google,
            collections,
            workspaces: WorkspaceUseCases {
                workspaces: workspaces.clone(),
                memberships: memberships.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                rag: Some(rag.clone()),
            },
            members: WorkspaceMemberUseCases {
                memberships: memberships.clone(),
                access: access.clone(),
                clock: clock.clone(),
                org_directory: OrgDirectoryUseCases {
                    directory: Some(directory.clone()),
                },
            },
            documents: document_cases,
            files: FileUseCases {
                blobs: blobs.clone(),
                documents: documents.clone(),
                realtime: realtime.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                references: FileReferences::default(),
            },
            folder_sharing: FolderSharingUseCases {
                folders: folders.clone(),
                placement: placement.clone(),
                access: access.clone(),
                clock: clock.clone(),
                org_directory: OrgDirectoryUseCases {
                    directory: Some(directory.clone()),
                },
            },
            access_list: AccessListUseCases {
                documents: documents.clone(),
                folders: folders.clone(),
                workspaces: workspace_rows,
                memberships: memberships.clone(),
                teamspaces: teamspaces.clone(),
                share_links: share_links.clone(),
                placement: placement.clone(),
                access: access.clone(),
                clock: clock.clone(),
            },
            folders: FolderUseCases {
                folders: folders.clone(),
                documents: documents.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                placement,
            },
            teamspaces: TeamspaceUseCases {
                teamspaces,
                documents: documents.clone(),
                folders: folders.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                org_directory: OrgDirectoryUseCases {
                    directory: Some(directory.clone()),
                },
            },
            favorites: FavoriteUseCases {
                favorites: Arc::new(MemoryFavorites::default()),
                documents: documents.clone(),
                access: access.clone(),
            },
            annotations: AnnotationUseCases {
                documents: documents.clone(),
                annotations: Arc::new(MemoryAnnotations::default()),
                realtime: realtime.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            },
            sharing: SharingUseCases {
                documents: documents.clone(),
                memberships: memberships.clone(),
                share_links,
                comments: Arc::new(MemoryComments::default()),
                access,
                clock: clock.clone(),
                ids,
                notifications: dispatcher,
                org_directory: OrgDirectoryUseCases {
                    directory: Some(directory),
                },
            },
            notifications: NotificationUseCases { notifications },
            realtime,
            snapshot_rows: snapshots,
            update_log,
            llm,
            rag,
            blobs,
            queue,
            mcp,
            connector_rows,
            google_port,
            google_rows,
            images,
            code,
            meetings,
            web_media,
            instruction_rows,
            scheduled_rows,
            clock,
            memberships,
            document_rows: documents,
            folder_rows: folders,
        }
    }

    pub async fn workspace(&self, name: &str) -> Workspace {
        self.workspaces.create(&alice(), name).await.unwrap()
    }

    pub async fn teamspace(&self, workspace: &Workspace, name: &str) -> Teamspace {
        self.teamspaces
            .create(&alice(), &workspace.id, name, "")
            .await
            .unwrap()
    }

    pub async fn document(&self, workspace: &Workspace, title: &str) -> Document {
        self.document_in(&workspace.id, title, None, None)
            .await
            .unwrap()
    }

    pub async fn child(&self, parent: &Document, title: &str) -> Document {
        let parent_id = Some(parent.id.clone());
        self.document_in(&parent.workspace_id, title, parent_id, None)
            .await
            .unwrap()
    }

    pub async fn team_document(&self, teamspace: &Teamspace, title: &str) -> Document {
        let teamspace_id = Some(teamspace.id.clone());
        self.document_in(&teamspace.workspace_id, title, None, teamspace_id)
            .await
            .unwrap()
    }

    pub async fn document_in(
        &self,
        workspace: &WorkspaceId,
        title: &str,
        parent_id: Option<DocumentId>,
        teamspace_id: Option<TeamspaceId>,
    ) -> AppResult<Document> {
        let title = title.to_owned();
        let new = CreateDocument {
            workspace_id: workspace.clone(),
            title,
            parent_id,
            teamspace_id,
            folder_id: None,
        };
        self.documents.create(&alice(), new).await
    }

    /// Gives a user a workspace role without going through an invite.
    pub async fn join(&self, workspace: &Workspace, user: &CallerContext, role: Role) {
        let membership = WorkspaceMembership {
            workspace_id: workspace.id.clone(),
            user_id: user.user_id.clone(),
            role,
            granted_at: self.clock.now(),
        };
        self.memberships
            .add_workspace_member(&membership)
            .await
            .unwrap();
    }

    pub async fn invite(&self, workspace: &Workspace, user: &CallerContext, role: Role) {
        let user = user.user_id.clone();
        self.sharing
            .invite_to_workspace(&alice(), &workspace.id, user, role)
            .await
            .unwrap();
    }

    pub async fn grant(&self, document: &Document, user: &CallerContext, role: Role) {
        let user = user.user_id.clone();
        self.sharing
            .grant_on_document(&alice(), &document.id, user, role)
            .await
            .unwrap();
    }

    /// A teamspace document, in a workspace of its own.
    pub async fn shared_document(&self, title: &str) -> (Workspace, Document) {
        let workspace = self.workspace("Docs").await;
        let teamspace = self.teamspace(&workspace, "Team").await;
        let document = self.team_document(&teamspace, title).await;
        (workspace, document)
    }

    /// Applies an edit as `caller`, which needs the editor role.
    pub async fn change(
        &self,
        caller: &CallerContext,
        document: &Document,
        edit: impl FnOnce(&YrsEngine, &[u8]) -> AppResult<Vec<u8>>,
    ) -> AppResult<()> {
        let state = self.realtime.current_state(caller, &document.id).await?;
        let update = edit(&YrsEngine, &state)?;
        self.realtime
            .apply(caller, &document.id, &update, None)
            .await
    }

    pub async fn add_blocks(&self, document: &Document, blocks: &[Value]) {
        let added = self
            .change(&alice(), document, |engine, state| {
                engine.append_blocks(state, blocks)
            })
            .await;
        added.unwrap();
    }

    pub async fn edit(&self, caller: &CallerContext, document: &Document) -> AppResult<()> {
        let block = [paragraph("edit", "x")];
        self.change(caller, document, |engine, state| {
            engine.append_blocks(state, &block)
        })
        .await
    }

    pub async fn blocks(&self, document: &Document) -> Vec<Value> {
        self.realtime
            .read_blocks(&alice(), &document.id)
            .await
            .unwrap()
    }
}

pub fn paragraph(id: &str, text: &str) -> Value {
    json!({"id": id, "type": "paragraph", "data": {"text": text}})
}

pub fn block_ids(blocks: &[Value]) -> Vec<&str> {
    blocks
        .iter()
        .map(|block| block["id"].as_str().unwrap())
        .collect()
}

pub fn block_texts(blocks: &[Value]) -> Vec<&str> {
    blocks
        .iter()
        .map(|block| block["data"]["text"].as_str().unwrap())
        .collect()
}

pub fn ids(documents: &[Document]) -> Vec<&DocumentId> {
    documents.iter().map(|document| &document.id).collect()
}

pub fn titles(documents: &[Document]) -> Vec<&str> {
    documents
        .iter()
        .map(|document| document.title.as_str())
        .collect()
}
