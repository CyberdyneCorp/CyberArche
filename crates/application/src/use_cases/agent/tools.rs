//! Runs the tool calls of the model. The model never names the document to edit:
//! editing tools always act on the open one.

use super::blocks::render_block;
use super::{AgentUseCases, Session, build_file_block, render, tool_specs};
use crate::error::{AppError, AppResult};
use crate::ports::google_workspace::NewCalendarEvent;
use crate::ports::llm::{ToolCall, ToolSpec};
use crate::ports::rag::RagQueryMode;
use crate::use_cases::connectors::ConnectorSession;
use crate::use_cases::excalidraw_scene::{Branch, build_mindmap};
use cyberarche_domain::DomainError;
use cyberarche_domain::connectors::split_qualified;
use cyberarche_domain::ids::{DocumentId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::pyvalue::{py_repr, py_str, str_repr, to_number};
use serde_json::{Map, Value, json};

/// Arguments chosen by the model, which may be missing or of the wrong type.
struct Arguments<'a>(&'a Map<String, Value>);

impl Arguments<'_> {
    /// The argument as trimmed text, empty when missing.
    fn text(&self, key: &str) -> String {
        match self.0.get(key) {
            None | Some(Value::Null) => String::new(),
            Some(value) => py_str(value).trim().to_owned(),
        }
    }

    fn required(&self, key: &str) -> AppResult<String> {
        match self.text(key) {
            text if text.is_empty() => Err(AppError::validation(&format!("{key} required"))),
            text => Ok(text),
        }
    }

    /// The argument as it was written, for document content.
    fn content(&self, key: &str) -> AppResult<String> {
        let value = self.0.get(key).filter(|value| !value.is_null());
        value
            .map(py_str)
            .ok_or_else(|| AppError::validation(&format!("{key} required")))
    }

    fn count(&self, key: &str, default: usize) -> usize {
        let number = self.0.get(key).and_then(to_number);
        match number.map(|number| number.as_f64()) {
            Some(number) if number >= 1.0 => number as usize,
            _ => default,
        }
    }

    fn list(&self, key: &str) -> &[Value] {
        let list = self.0.get(key).and_then(Value::as_array);
        list.map(Vec::as_slice).unwrap_or_default()
    }

    fn texts(&self, key: &str) -> Vec<String> {
        self.list(key).iter().map(py_str).collect()
    }
}

fn not_configured(what: &str) -> AppError {
    AppError::validation(&format!("{what} not configured"))
}

fn unknown_tool(name: &str) -> AppError {
    AppError::validation(&format!("unknown tool {}", str_repr(name)))
}

fn or_empty(text: String, empty: &str) -> String {
    if text.is_empty() {
        empty.to_owned()
    } else {
        text
    }
}

fn edit_error(error: &AppError) -> String {
    match error.domain() {
        Some(DomainError::NotAuthorized(_)) => {
            "you do not have permission to edit this document".to_owned()
        }
        _ => error.to_string(),
    }
}

impl AgentUseCases {
    /// The tools this session may use, given its token and connections.
    pub async fn available_tools(&self, session: &Session<'_>) -> AppResult<Vec<ToolSpec>> {
        let signed_in = session.access_token().is_some();
        let groups = [
            ("editing", true),
            ("mindmap", true),
            ("reading", true),
            ("image", self.images.is_some()),
            ("python", self.code.is_some()),
            ("meetings", self.meetings.is_some() && signed_in),
            ("web_media", self.web_media.is_some() && signed_in),
            ("memory", self.persona.is_some()),
        ];
        let mut tools: Vec<ToolSpec> = groups
            .into_iter()
            .filter(|(_, offered)| *offered)
            .flat_map(|(name, _)| tool_specs::group(name))
            .filter(|spec| !(session.background && tool_specs::is_destructive(&spec.name)))
            .cloned()
            .collect();
        if let Some(google) = &self.google {
            let connection = google.status(session.caller, session.workspace).await?;
            if let Some(connection) = connection.filter(|connection| connection.is_usable()) {
                tools.extend(tool_specs::google(&connection).cloned());
            }
        }
        if let Some(connectors) = &self.connectors {
            let external = connectors
                .tools(session.caller, session.workspace, session.connector_scope())
                .await?;
            tools.extend(external);
        }
        Ok(tools)
    }

    /// Runs a tool. Failures are returned as text for the model to act on.
    pub async fn run_tool(&self, session: &Session<'_>, call: &ToolCall) -> String {
        let name = call.name.as_str();
        let arguments = Arguments(&call.arguments);
        let in_group = |group| tool_specs::is_in_group(name, group);
        let result = if session.background && tool_specs::is_destructive(name) {
            Err("destructive tools are disabled for background runs".to_owned())
        } else if in_group("meetings") {
            let result = self.meetings_tool(session, name, &arguments).await;
            result.map_err(|error| render::meetings_error(&error))
        } else if in_group("web_media") {
            let result = self.web_media_tool(session, name, &arguments).await;
            result.map_err(|error| render::web_media_error(&error))
        } else if ["editing", "mindmap", "image", "python"]
            .into_iter()
            .any(in_group)
        {
            let result = self.document_tool(session, name, &arguments).await;
            result.map_err(|error| edit_error(&error))
        } else {
            let result = self.workspace_tool(session, call, &arguments).await;
            result.map_err(|error| error.to_string())
        };
        result.unwrap_or_else(|error| format!("error: {error}"))
    }

    async fn workspace_tool(
        &self,
        session: &Session<'_>,
        call: &ToolCall,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let name = call.name.as_str();
        match name {
            "rag_query" => {
                let workspace = WorkspaceId(arguments.required("workspace_id")?);
                let query = arguments.required("query")?;
                self.knowledge
                    .query(session.caller, &workspace, &query, RagQueryMode::Hybrid)
                    .await
            }
            "read_document" => {
                let id = DocumentId(arguments.required("document_id")?);
                let (document, content) = self.document_context(session.caller, &id).await?;
                Ok(format!("# {}\n{content}", document.title))
            }
            "remember" | "list_memories" | "forget" => {
                self.memory_tool(session, name, arguments).await
            }
            name if name.starts_with("google_") && split_qualified(name).is_none() => {
                self.google_tool(session, name, arguments).await
            }
            name => match &self.connectors {
                Some(connectors) if split_qualified(name).is_some() => {
                    let scope: ConnectorSession<'_> = session.connector_scope();
                    connectors
                        .call(
                            session.caller,
                            session.workspace,
                            name,
                            &call.arguments,
                            scope,
                        )
                        .await
                }
                _ => Err(unknown_tool(name)),
            },
        }
    }

    async fn document_tool(
        &self,
        session: &Session<'_>,
        name: &str,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let (caller, document) = (session.caller, session.document);
        match name {
            "insert_blocks" => self.insert_tool(session, arguments).await,
            "update_block" => {
                let id = arguments.required("block_id")?;
                let data = json!({"text": arguments.content("text")?});
                self.update_block(caller, document, &id, &data).await?;
                Ok(format!("updated block {id}"))
            }
            "update_table" => {
                let id = arguments.required("block_id")?;
                let data = table_data(arguments)?;
                self.update_block(caller, document, &id, &data).await?;
                Ok(format!("updated table {id}"))
            }
            "delete_block" => {
                let id = arguments.required("block_id")?;
                self.delete_block(caller, document, &id).await?;
                Ok(format!("deleted block {id}"))
            }
            "create_mindmap" => self.mindmap_tool(session, arguments).await,
            "generate_image" => self.image_tool(session, arguments).await,
            "run_python" => self.python_tool(session, arguments).await,
            _ => Err(unknown_tool(name)),
        }
    }

    async fn insert_tool(
        &self,
        session: &Session<'_>,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let new_block = |block: &Value| {
            let kind = block.get("type").cloned().unwrap_or("paragraph".into());
            let data = block.get("data").cloned().unwrap_or(json!({}));
            json!({"id": self.ids.new_id(), "type": kind, "data": data})
        };
        let blocks: Vec<Value> = arguments.list("blocks").iter().map(new_block).collect();
        if blocks.is_empty() {
            return Err(AppError::validation("no blocks provided"));
        }
        self.apply_blocks(session.caller, session.document, &blocks)
            .await?;
        let ids: Value = blocks.iter().map(|block| block["id"].clone()).collect();
        Ok(format!(
            "inserted {} block(s): {}",
            blocks.len(),
            py_repr(&ids)
        ))
    }

    async fn mindmap_tool(
        &self,
        session: &Session<'_>,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let central = arguments
            .required("central")
            .map_err(|_| AppError::validation("central topic required"))?;
        let branches: Vec<Branch> = arguments.list("branches").iter().map(branch).collect();
        if branches.is_empty() {
            return Err(AppError::validation("at least one branch required"));
        }
        let scene = build_mindmap(&central, &branches).to_string();
        let block = json!({
            "id": self.ids.new_id(), "type": "excalidraw", "data": {"scene": scene},
        });
        self.apply_blocks(session.caller, session.document, &[block])
            .await?;
        let count = branches.len();
        Ok(format!(
            "created a mind map for '{central}' with {count} branch(es)"
        ))
    }

    async fn image_tool(
        &self,
        session: &Session<'_>,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let Some(images) = &self.images else {
            return Err(not_configured("image generation is"));
        };
        let prompt = arguments.required("prompt")?;
        let size = or_empty(arguments.text("size"), "1024x1024");
        // Checked first, because generating an image costs money.
        self.require_document(session.caller, session.document, Role::Editor)
            .await?;
        let image = images.generate(&prompt, &size).await?;
        let url = self
            .store_file(session.workspace, image.content, image.content_type)
            .await?;
        let block = build_file_block(self.ids.as_ref(), &url, &prompt);
        self.apply_blocks(session.caller, session.document, &[block])
            .await?;
        Ok(format!("generated and inserted an image for: {prompt}"))
    }

    /// Runs code and inserts the figures it made.
    async fn python_tool(
        &self,
        session: &Session<'_>,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let Some(code) = &self.code else {
            return Err(not_configured("code execution is"));
        };
        let source = arguments.required("code")?;
        self.require_document(session.caller, session.document, Role::Editor)
            .await?;
        let mut outcome = code.run(&source).await?;
        let mut blocks = Vec::new();
        for image in std::mem::take(&mut outcome.images) {
            let url = self
                .store_file(session.workspace, image.content, image.content_type)
                .await?;
            let block = build_file_block(self.ids.as_ref(), &url, "Generated by run_python");
            blocks.push(block);
        }
        if !blocks.is_empty() {
            self.apply_blocks(session.caller, session.document, &blocks)
                .await?;
        }
        Ok(render::python_result(&outcome, blocks.len()))
    }

    async fn meetings_tool(
        &self,
        session: &Session<'_>,
        name: &str,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let Some(meetings) = &self.meetings else {
            return Err(not_configured("meeting transcripts are"));
        };
        let token = session
            .access_token()
            .ok_or_else(|| AppError::validation("sign in required to access meetings"))?;
        match name {
            "list_meetings" => {
                let limit = arguments.count("limit", 20);
                let recordings = meetings.list_recordings(token, limit).await?;
                Ok(render::meeting_list(&recordings))
            }
            "get_meeting_transcript" => {
                let id = arguments.required("recording_id")?;
                let recording = meetings.get_recording(token, &id).await?;
                Ok(render::meeting_transcript(&recording))
            }
            "ask_meetings" => {
                let question = arguments.required("question")?;
                meetings.ask(token, &question).await
            }
            _ => Err(unknown_tool(name)),
        }
    }

    async fn web_media_tool(
        &self,
        session: &Session<'_>,
        name: &str,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let Some(web_media) = &self.web_media else {
            return Err(not_configured("web and media tools are"));
        };
        let token = session
            .access_token()
            .ok_or_else(|| AppError::validation("sign in required to use web and media tools"))?;
        match name {
            "web_search" => {
                let query = arguments.required("query")?;
                let limit = arguments.count("num", 10);
                let results = web_media.search(token, &query, limit).await?;
                Ok(render::search_results(&results))
            }
            "youtube_transcript" => {
                let video = arguments.required("video")?;
                let lang = Some(arguments.text("lang")).filter(|lang| !lang.is_empty());
                let transcript = web_media
                    .youtube_transcript(token, &video, lang.as_deref())
                    .await?;
                Ok(render::transcript(&transcript))
            }
            "youtube_playlist" => {
                let playlist = arguments.required("playlist")?;
                let videos = web_media.youtube_playlist(token, &playlist).await?;
                Ok(render::playlist(&videos))
            }
            _ => Err(unknown_tool(name)),
        }
    }

    async fn memory_tool(
        &self,
        session: &Session<'_>,
        name: &str,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let Some(persona) = &self.persona else {
            return Err(not_configured("agent memory is"));
        };
        let (caller, workspace) = (session.caller, session.workspace);
        match name {
            "remember" => {
                let note = arguments.required("note")?;
                let memory = persona.add_memory(caller, workspace, &note).await?;
                Ok(format!("remembered (id={})", memory.id))
            }
            "list_memories" => {
                let memories = persona.list_memories(caller, workspace).await?;
                Ok(render::memories(&memories))
            }
            _ => {
                let id = arguments.required("memory_id")?.into();
                persona.delete_memory(caller, workspace, &id).await?;
                Ok(format!("forgot memory {id}"))
            }
        }
    }

    async fn google_tool(
        &self,
        session: &Session<'_>,
        name: &str,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let Some(google) = &self.google else {
            return Err(not_configured("Google Workspace is"));
        };
        let (caller, workspace) = (session.caller, session.workspace);
        let text = |key| arguments.text(key);
        match name {
            "google_gmail_search" => {
                let messages = google
                    .gmail_search(caller, workspace, &text("query"))
                    .await?;
                Ok(render::gmail(&messages))
            }
            "google_gmail_read" => {
                let id = text("message_id");
                let message = google.gmail_read(caller, workspace, &id).await?;
                let (subject, sender) = (&message.subject, &message.sender);
                Ok(format!("{subject} — from {sender}\n\n{}", message.body))
            }
            "google_drive_search" => {
                let files = google
                    .drive_search(caller, workspace, &text("query"))
                    .await?;
                Ok(render::drive_files(&files))
            }
            "google_sheets_read" => {
                let (sheet, range) = (text("spreadsheet_id"), text("range"));
                let values = google
                    .sheets_read(caller, workspace, &sheet, &range)
                    .await?;
                Ok(or_empty(values, "(empty sheet)"))
            }
            "google_slides_read" => {
                let id = text("presentation_id");
                let slides = google.slides_read(caller, workspace, &id).await?;
                Ok(or_empty(slides, "(empty presentation)"))
            }
            "google_import_doc" => {
                let blocks = google
                    .import_doc(caller, workspace, &text("doc_id"))
                    .await?;
                if blocks.is_empty() {
                    return Ok("the doc was empty".to_owned());
                }
                self.apply_blocks(caller, session.document, &blocks).await?;
                let count = blocks.len();
                Ok(format!("imported {count} block(s) from the Google Doc"))
            }
            _ => self.calendar_tool(session, name, arguments).await,
        }
    }

    async fn calendar_tool(
        &self,
        session: &Session<'_>,
        name: &str,
        arguments: &Arguments<'_>,
    ) -> AppResult<String> {
        let Some(google) = &self.google else {
            return Err(not_configured("Google Workspace is"));
        };
        let (caller, workspace) = (session.caller, session.workspace);
        let (from, to) = (arguments.text("time_min"), arguments.text("time_max"));
        match name {
            "google_calendar_list" => {
                let events = google.calendar_list(caller, workspace, &from, &to).await?;
                Ok(render::calendar_events(&events))
            }
            "google_free_busy" => {
                let periods = google
                    .calendar_free_busy(caller, workspace, &from, &to)
                    .await?;
                Ok(render::busy_periods(&periods))
            }
            "google_calendar_create_event" => {
                let event = NewCalendarEvent {
                    summary: arguments.text("summary"),
                    start: arguments.text("start"),
                    end: arguments.text("end"),
                    attendees: arguments.texts("attendees"),
                };
                let id = google
                    .calendar_create_event(caller, workspace, &event)
                    .await?;
                Ok(format!("created calendar event (id={id})"))
            }
            _ => Err(unknown_tool(name)),
        }
    }

    pub(super) fn render_document(blocks: &[Value]) -> String {
        if blocks.is_empty() {
            return "(empty)".to_owned();
        }
        let lines: Vec<String> = blocks.iter().map(render_block).collect();
        lines.join("\n")
    }
}

/// The new cells of a table. A missing header leaves the current one.
fn table_data(arguments: &Arguments<'_>) -> AppResult<Value> {
    let row = |row: &Value| {
        let cells = row.as_array()?.iter();
        Some(cells.map(|cell| json!(py_str(cell))).collect::<Value>())
    };
    let rows: Option<Value> = arguments.list("rows").iter().map(row).collect();
    let rows = rows.ok_or_else(|| AppError::validation("each row must be a list of cells"))?;
    let mut data = json!({"rows": rows});
    if arguments.0.get("header").is_some_and(Value::is_array) {
        data["header"] = arguments.texts("header").into();
    }
    Ok(data)
}

/// A branch is a label, or an object with a label and children.
fn branch(value: &Value) -> Branch {
    let Some(fields) = value.as_object() else {
        return Branch {
            label: py_str(value),
            children: Vec::new(),
        };
    };
    let fields = Arguments(fields);
    Branch {
        label: fields.text("label"),
        children: fields.texts("children"),
    }
}
