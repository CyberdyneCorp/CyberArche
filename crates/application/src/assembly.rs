//! Connects the use cases to a set of adapters, the same for every role of the
//! service (architecture-quality spec).

use crate::authz::{AccessComparison, AccessControl};
use crate::memory;
use crate::ports::access_changes::AccessChanges;
use crate::ports::agent::AgentRunRepository;
use crate::ports::agent_memory::{AgentMemoryRepository, CustomInstructionsRepository};
use crate::ports::annotations::AnnotationRepository;
use crate::ports::api_keys::ApiKeyRepository;
use crate::ports::bus::PeerBus;
use crate::ports::code_exec::CodeExecution;
use crate::ports::collections::{CollectionRepository, ReminderStateRepository};
use crate::ports::crdt::{CrdtEngine, UpdateLog};
use crate::ports::extraction::FileExtractor;
use crate::ports::folders::FolderRepository;
use crate::ports::google_workspace::{GoogleConnectionRepository, GoogleWorkspace};
use crate::ports::identity::Directory;
use crate::ports::images::ImageGeneration;
use crate::ports::inferred_links::InferredLinkRepository;
use crate::ports::llm::Llm;
use crate::ports::mcp::{ConnectorRepository, McpClient, SecretBox};
use crate::ports::meetings::Meetings;
use crate::ports::notifications::{
    NotificationChannel, NotificationPreferencesRepository, NotificationRepository,
    PushSubscriptionRepository,
};
use crate::ports::queue::TaskQueue;
use crate::ports::rag::{IngestionRepository, Rag};
use crate::ports::repositories::{
    DocumentRepository, MembershipRepository, SnapshotRepository, WorkspaceRepository,
};
use crate::ports::scheduled_agents::ScheduledAgentRepository;
use crate::ports::sharing::{CommentRepository, ShareLinkRepository};
use crate::ports::skills::AgentSkillRepository;
use crate::ports::storage::BlobStorage;
use crate::ports::teamspaces::{FavoriteRepository, TeamspaceRepository};
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::ports::templates::TemplateRepository;
use crate::ports::web_media::WebMedia;
use crate::use_cases::access_delivery::AccessDelivery;
use crate::use_cases::access_list::AccessListUseCases;
use crate::use_cases::access_sync::AccessSync;
use crate::use_cases::agent::AgentUseCases;
use crate::use_cases::agent_persona::AgentPersonaUseCases;
use crate::use_cases::annotations::AnnotationUseCases;
use crate::use_cases::api_keys::ApiKeyUseCases;
use crate::use_cases::collection_reminders::CollectionReminderUseCases;
use crate::use_cases::collections::CollectionUseCases;
use crate::use_cases::connectors::ConnectorUseCases;
use crate::use_cases::document_import::ImportUseCases;
use crate::use_cases::documents::DocumentUseCases;
use crate::use_cases::files::{FileReferences, FileUseCases};
use crate::use_cases::folder_sharing::FolderSharingUseCases;
use crate::use_cases::folders::FolderUseCases;
use crate::use_cases::google_workspace::GoogleWorkspaceUseCases;
use crate::use_cases::knowledge::KnowledgeUseCases;
use crate::use_cases::links::LinksUseCases;
use crate::use_cases::meeting_notes::MeetingNotesUseCases;
use crate::use_cases::members::WorkspaceMemberUseCases;
use crate::use_cases::notifications::{
    NotificationDigestUseCases, NotificationDispatcher, NotificationPreferencesUseCases,
    NotificationUseCases, PushSubscriptionUseCases,
};
use crate::use_cases::org_directory::OrgDirectoryUseCases;
use crate::use_cases::placement::Placement;
use crate::use_cases::realtime::RealtimeUseCases;
use crate::use_cases::scheduled_agents::ScheduledAgentUseCases;
use crate::use_cases::search::SearchUseCases;
use crate::use_cases::sharing::SharingUseCases;
use crate::use_cases::skills::AgentSkillUseCases;
use crate::use_cases::snapshots::SnapshotUseCases;
use crate::use_cases::teamspaces::{FavoriteUseCases, TeamspaceUseCases};
use crate::use_cases::templates::TemplateUseCases;
use crate::use_cases::workspace_chat::WorkspaceChatUseCases;
use crate::use_cases::workspaces::WorkspaceUseCases;
use chrono::Duration;
use std::sync::Arc;

#[derive(Clone)]
pub struct Repositories {
    pub workspaces: Arc<dyn WorkspaceRepository>,
    pub documents: Arc<dyn DocumentRepository>,
    pub snapshots: Arc<dyn SnapshotRepository>,
    pub memberships: Arc<dyn MembershipRepository>,
    pub update_log: Arc<dyn UpdateLog>,
    pub ingestions: Arc<dyn IngestionRepository>,
    pub agent_runs: Arc<dyn AgentRunRepository>,
    pub connectors: Arc<dyn ConnectorRepository>,
    pub share_links: Arc<dyn ShareLinkRepository>,
    pub comments: Arc<dyn CommentRepository>,
    pub annotations: Arc<dyn AnnotationRepository>,
    pub api_keys: Arc<dyn ApiKeyRepository>,
    pub teamspaces: Arc<dyn TeamspaceRepository>,
    pub favorites: Arc<dyn FavoriteRepository>,
    pub collections: Arc<dyn CollectionRepository>,
    pub reminders: Arc<dyn ReminderStateRepository>,
    pub folders: Arc<dyn FolderRepository>,
    pub inferred_links: Arc<dyn InferredLinkRepository>,
    pub notifications: Arc<dyn NotificationRepository>,
    pub notification_prefs: Arc<dyn NotificationPreferencesRepository>,
    pub push_subscriptions: Arc<dyn PushSubscriptionRepository>,
    pub templates: Arc<dyn TemplateRepository>,
    pub custom_instructions: Arc<dyn CustomInstructionsRepository>,
    pub agent_memories: Arc<dyn AgentMemoryRepository>,
    pub agent_skills: Arc<dyn AgentSkillRepository>,
    pub scheduled_agents: Arc<dyn ScheduledAgentRepository>,
    pub google_connections: Arc<dyn GoogleConnectionRepository>,
    pub access_changes: Arc<dyn AccessChanges>,
}

impl Repositories {
    /// Keeps everything in this process, for tests and local use.
    pub fn in_memory(clock: Arc<dyn Clock>) -> Self {
        let workspaces = Arc::new(memory::MemoryWorkspaces::default());
        let teamspaces = Arc::new(memory::MemoryTeamspaces::default());
        let documents = Arc::new(memory::MemoryDocuments::default());
        let folders = Arc::new(memory::MemoryFolders::of(documents.clone()));
        let access_changes = memory::MemoryAccessChanges::of(
            workspaces.clone(),
            teamspaces.clone(),
            folders.clone(),
            documents.clone(),
        );
        Self {
            workspaces,
            documents,
            snapshots: Arc::new(memory::MemorySnapshots::default()),
            memberships: Arc::new(memory::MemoryMemberships::default()),
            update_log: Arc::new(memory::MemoryUpdateLog::new(clock)),
            ingestions: Arc::new(memory::MemoryIngestions::default()),
            agent_runs: Arc::new(memory::MemoryAgentRuns::default()),
            connectors: Arc::new(memory::MemoryConnectors::default()),
            share_links: Arc::new(memory::MemoryShareLinks::default()),
            comments: Arc::new(memory::MemoryComments::default()),
            annotations: Arc::new(memory::MemoryAnnotations::default()),
            api_keys: Arc::new(memory::MemoryApiKeys::default()),
            teamspaces,
            favorites: Arc::new(memory::MemoryFavorites::default()),
            collections: Arc::new(memory::MemoryCollections::default()),
            reminders: Arc::new(memory::MemoryReminderState::default()),
            folders,
            inferred_links: Arc::new(memory::MemoryInferredLinks::default()),
            notifications: Arc::new(memory::MemoryNotifications::default()),
            notification_prefs: Arc::new(memory::MemoryPreferences::default()),
            push_subscriptions: Arc::new(memory::MemoryPushSubscriptions::default()),
            templates: Arc::new(memory::MemoryTemplates::default()),
            custom_instructions: Arc::new(memory::MemoryCustomInstructions::default()),
            agent_memories: Arc::new(memory::MemoryAgentMemories::default()),
            agent_skills: Arc::new(memory::MemoryAgentSkills::default()),
            scheduled_agents: Arc::new(memory::MemoryScheduledAgents::default()),
            google_connections: Arc::new(memory::MemoryGoogleConnections::default()),
            access_changes: Arc::new(access_changes),
        }
    }
}

/// Everything but storage. A service that is not configured is `None`, and what
/// depends on it is then not offered.
#[derive(Clone)]
pub struct Services {
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub engine: Arc<dyn CrdtEngine>,
    pub extractor: Arc<dyn FileExtractor>,
    pub blobs: Arc<dyn BlobStorage>,
    pub queue: Arc<dyn TaskQueue>,
    pub bus: Arc<dyn PeerBus>,
    pub secrets: Arc<dyn SecretBox>,
    pub llm: Arc<dyn Llm>,
    /// Recorded for runs whose response does not name a model.
    pub model_name: String,
    pub rag: Arc<dyn Rag>,
    pub mcp_client: Arc<dyn McpClient>,
    pub directory: Option<Arc<dyn Directory>>,
    pub images: Option<Arc<dyn ImageGeneration>>,
    pub code: Option<Arc<dyn CodeExecution>>,
    pub meetings: Option<Arc<dyn Meetings>>,
    pub web_media: Option<Arc<dyn WebMedia>>,
    pub google: Option<Arc<dyn GoogleWorkspace>>,
    pub channels: Vec<Arc<dyn NotificationChannel>>,
    /// The relationship graph that decides about access in place of the local rules, and
    /// what brings changes to it.
    pub access_graph: Option<Arc<AccessSync>>,
    /// Compares what the local rules decide with the relationship graph.
    pub access_comparison: Option<Arc<AccessComparison>>,
    /// The least time between two digests to one user.
    pub digest_interval: Duration,
}

pub struct UseCases {
    pub workspaces: WorkspaceUseCases,
    pub members: WorkspaceMemberUseCases,
    pub org_directory: OrgDirectoryUseCases,
    pub documents: Arc<DocumentUseCases>,
    pub snapshots: SnapshotUseCases,
    pub realtime: Arc<RealtimeUseCases>,
    pub knowledge: Arc<KnowledgeUseCases>,
    pub connectors: Arc<ConnectorUseCases>,
    pub agent: Arc<AgentUseCases>,
    pub scheduled_agents: ScheduledAgentUseCases,
    pub meeting_notes: MeetingNotesUseCases,
    pub document_import: ImportUseCases,
    pub google: Option<Arc<GoogleWorkspaceUseCases>>,
    pub persona: Arc<AgentPersonaUseCases>,
    pub skills: AgentSkillUseCases,
    pub sharing: SharingUseCases,
    pub annotations: AnnotationUseCases,
    pub api_keys: ApiKeyUseCases,
    pub teamspaces: TeamspaceUseCases,
    pub favorites: FavoriteUseCases,
    pub collections: Arc<CollectionUseCases>,
    pub collection_reminders: CollectionReminderUseCases,
    pub folders: FolderUseCases,
    pub folder_sharing: FolderSharingUseCases,
    pub access_list: AccessListUseCases,
    pub files: FileUseCases,
    pub links: LinksUseCases,
    pub search: Arc<SearchUseCases>,
    pub workspace_chat: WorkspaceChatUseCases,
    pub notifications: NotificationUseCases,
    pub notification_prefs: NotificationPreferencesUseCases,
    pub push_subscriptions: PushSubscriptionUseCases,
    pub notification_digest: NotificationDigestUseCases,
    pub templates: TemplateUseCases,
}

/// The use cases that others build on.
struct Core {
    access: AccessControl,
    placement: Placement,
    documents: Arc<DocumentUseCases>,
    realtime: Arc<RealtimeUseCases>,
    knowledge: Arc<KnowledgeUseCases>,
    connectors: Arc<ConnectorUseCases>,
    google: Option<Arc<GoogleWorkspaceUseCases>>,
    persona: Arc<AgentPersonaUseCases>,
    dispatcher: Arc<NotificationDispatcher>,
}

impl Core {
    fn new(rows: &Repositories, services: &Services) -> Self {
        let access = AccessControl::new(
            rows.memberships.clone(),
            rows.teamspaces.clone(),
            rows.share_links.clone(),
            rows.folders.clone(),
            services.clock.clone(),
        );
        let access = match &services.access_comparison {
            Some(comparison) => access.compared_by(comparison.clone()),
            None => access,
        };
        let access = match &services.access_graph {
            Some(graph) => access
                .decided_by(graph.relationships.clone(), graph.changes.clone())
                .delivered_by(AccessDelivery(graph.clone())),
            None => access,
        };
        let placement = Placement {
            documents: rows.documents.clone(),
            folders: rows.folders.clone(),
            teamspaces: rows.teamspaces.clone(),
            access: access.clone(),
        };
        let (clock, ids) = (&services.clock, &services.ids);
        let google = |google: &Arc<dyn GoogleWorkspace>| {
            Arc::new(GoogleWorkspaceUseCases {
                connections: rows.google_connections.clone(),
                google: google.clone(),
                secrets: services.secrets.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            })
        };
        Self {
            documents: Arc::new(DocumentUseCases {
                documents: rows.documents.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                teamspaces: rows.teamspaces.clone(),
                folders: rows.folders.clone(),
                workspaces: rows.workspaces.clone(),
                placement: placement.clone(),
            }),
            realtime: Arc::new(RealtimeUseCases {
                documents: rows.documents.clone(),
                update_log: rows.update_log.clone(),
                engine: services.engine.clone(),
                access: access.clone(),
                snapshots: rows.snapshots.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                bus: services.bus.clone(),
            }),
            knowledge: Arc::new(KnowledgeUseCases {
                workspaces: rows.workspaces.clone(),
                ingestions: rows.ingestions.clone(),
                rag: services.rag.clone(),
                access: access.clone(),
                clock: clock.clone(),
                blobs: services.blobs.clone(),
                queue: Some(services.queue.clone()),
            }),
            connectors: Arc::new(ConnectorUseCases {
                connectors: rows.connectors.clone(),
                client: services.mcp_client.clone(),
                secrets: services.secrets.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            }),
            google: services.google.as_ref().map(google),
            persona: Arc::new(AgentPersonaUseCases {
                instructions: rows.custom_instructions.clone(),
                memories: rows.agent_memories.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            }),
            dispatcher: Arc::new(NotificationDispatcher {
                notifications: rows.notifications.clone(),
                preferences: rows.notification_prefs.clone(),
                channels: services.channels.clone(),
            }),
            access,
            placement,
        }
    }

    fn agent(&self, rows: &Repositories, services: &Services) -> AgentUseCases {
        AgentUseCases {
            llm: services.llm.clone(),
            documents: rows.documents.clone(),
            realtime: self.realtime.clone(),
            knowledge: self.knowledge.clone(),
            runs: rows.agent_runs.clone(),
            extractor: services.extractor.clone(),
            engine: services.engine.clone(),
            access: self.access.clone(),
            clock: services.clock.clone(),
            ids: services.ids.clone(),
            blobs: services.blobs.clone(),
            model_name: services.model_name.clone(),
            connectors: Some(self.connectors.clone()),
            images: services.images.clone(),
            code: services.code.clone(),
            meetings: services.meetings.clone(),
            web_media: services.web_media.clone(),
            persona: Some(self.persona.clone()),
            google: self.google.clone(),
        }
    }
}

impl UseCases {
    pub fn new(rows: &Repositories, services: &Services) -> Self {
        let core = Core::new(rows, services);
        let agent = Arc::new(core.agent(rows, services));
        let Core {
            access,
            placement,
            documents,
            realtime,
            knowledge,
            connectors,
            google,
            persona,
            dispatcher,
        } = core;
        let (clock, ids) = (&services.clock, &services.ids);
        let org_directory = OrgDirectoryUseCases {
            directory: services.directory.clone(),
        };
        let collections = Arc::new(CollectionUseCases {
            collections: rows.collections.clone(),
            document_rows: rows.documents.clone(),
            documents: documents.clone(),
            access: access.clone(),
            clock: clock.clone(),
            ids: ids.clone(),
        });
        let search = Arc::new(SearchUseCases {
            documents: rows.documents.clone(),
            realtime: realtime.clone(),
            access: access.clone(),
        });
        Self {
            workspaces: WorkspaceUseCases {
                workspaces: rows.workspaces.clone(),
                memberships: rows.memberships.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                rag: Some(services.rag.clone()),
            },
            members: WorkspaceMemberUseCases {
                memberships: rows.memberships.clone(),
                access: access.clone(),
                clock: clock.clone(),
                org_directory: org_directory.clone(),
            },
            org_directory: org_directory.clone(),
            snapshots: SnapshotUseCases {
                snapshots: rows.snapshots.clone(),
                documents: rows.documents.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                realtime: realtime.clone(),
            },
            scheduled_agents: ScheduledAgentUseCases {
                tasks: rows.scheduled_agents.clone(),
                agent: agent.clone(),
                documents: documents.clone(),
                notifications: dispatcher.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            },
            meeting_notes: MeetingNotesUseCases {
                meetings: services.meetings.clone(),
                llm: services.llm.clone(),
                documents: documents.clone(),
                agent: agent.clone(),
                ids: ids.clone(),
            },
            document_import: ImportUseCases {
                documents: documents.clone(),
                agent: agent.clone(),
                extractor: services.extractor.clone(),
                collections: collections.clone(),
                ids: ids.clone(),
            },
            skills: AgentSkillUseCases {
                skills: rows.agent_skills.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            },
            sharing: SharingUseCases {
                documents: rows.documents.clone(),
                memberships: rows.memberships.clone(),
                share_links: rows.share_links.clone(),
                comments: rows.comments.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                notifications: dispatcher.clone(),
                org_directory: org_directory.clone(),
            },
            annotations: AnnotationUseCases {
                documents: rows.documents.clone(),
                annotations: rows.annotations.clone(),
                realtime: realtime.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            },
            api_keys: ApiKeyUseCases {
                keys: rows.api_keys.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
            },
            teamspaces: TeamspaceUseCases {
                teamspaces: rows.teamspaces.clone(),
                documents: rows.documents.clone(),
                folders: rows.folders.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                org_directory: org_directory.clone(),
            },
            favorites: FavoriteUseCases {
                favorites: rows.favorites.clone(),
                documents: rows.documents.clone(),
                access: access.clone(),
            },
            collection_reminders: CollectionReminderUseCases {
                collections: rows.collections.clone(),
                documents: rows.documents.clone(),
                reminders: rows.reminders.clone(),
                dispatcher: dispatcher.clone(),
                ids: ids.clone(),
            },
            folder_sharing: FolderSharingUseCases {
                folders: rows.folders.clone(),
                placement: placement.clone(),
                access: access.clone(),
                clock: clock.clone(),
                org_directory,
            },
            access_list: AccessListUseCases {
                documents: rows.documents.clone(),
                folders: rows.folders.clone(),
                workspaces: rows.workspaces.clone(),
                memberships: rows.memberships.clone(),
                teamspaces: rows.teamspaces.clone(),
                share_links: rows.share_links.clone(),
                placement: placement.clone(),
                access: access.clone(),
                clock: clock.clone(),
            },
            folders: FolderUseCases {
                folders: rows.folders.clone(),
                documents: rows.documents.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                placement,
            },
            files: FileUseCases {
                blobs: services.blobs.clone(),
                documents: rows.documents.clone(),
                realtime: realtime.clone(),
                access: access.clone(),
                clock: clock.clone(),
                ids: ids.clone(),
                references: FileReferences::default(),
            },
            links: LinksUseCases {
                documents: rows.documents.clone(),
                realtime: realtime.clone(),
                access: access.clone(),
                llm: services.llm.clone(),
                inferred: rows.inferred_links.clone(),
                clock: clock.clone(),
            },
            workspace_chat: WorkspaceChatUseCases {
                llm: services.llm.clone(),
                rag: services.rag.clone(),
                workspaces: rows.workspaces.clone(),
                search: search.clone(),
                access: access.clone(),
                persona: persona.clone(),
            },
            notifications: NotificationUseCases {
                notifications: rows.notifications.clone(),
            },
            notification_prefs: NotificationPreferencesUseCases {
                preferences: rows.notification_prefs.clone(),
            },
            push_subscriptions: PushSubscriptionUseCases {
                subscriptions: rows.push_subscriptions.clone(),
                clock: clock.clone(),
            },
            notification_digest: NotificationDigestUseCases {
                notifications: rows.notifications.clone(),
                preferences: rows.notification_prefs.clone(),
                channels: services.channels.clone(),
                min_interval: services.digest_interval,
            },
            templates: TemplateUseCases {
                templates: rows.templates.clone(),
                documents: documents.clone(),
                realtime: realtime.clone(),
                access,
                clock: clock.clone(),
                ids: ids.clone(),
            },
            documents,
            realtime,
            knowledge,
            connectors,
            agent,
            google,
            persona,
            collections,
            search,
        }
    }
}
