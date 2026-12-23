//! Tool results as text for the model.

use crate::error::AppError;
use crate::ports::code_exec::CodeExecutionResult;
use crate::ports::meetings::{MeetingSummary, MeetingTranscript};
use crate::ports::web_media::{PlaylistVideo, SearchResult, Transcript};
use cyberarche_domain::agent_persona::AgentMemory;
use cyberarche_domain::google_workspace::{BusyPeriod, CalendarEvent, DriveFile, GmailMessage};

/// A titled list, or `empty` when there is nothing to list.
fn listing<T>(title: &str, empty: &str, items: &[T], line: impl Fn(&T) -> String) -> String {
    if items.is_empty() {
        return empty.to_owned();
    }
    let lines: Vec<String> = items.iter().map(line).collect();
    format!("{title}:\n{}", lines.join("\n"))
}

fn filled(text: Option<&String>) -> Option<&str> {
    text.map(String::as_str).filter(|text| !text.is_empty())
}

pub fn meeting_list(meetings: &[MeetingSummary]) -> String {
    listing("meetings", "no meetings found", meetings, |meeting| {
        format!(
            "- id={} | {} | {} | {}",
            meeting.id,
            filled(meeting.captured_at.as_ref()).unwrap_or("unknown time"),
            meeting.status,
            filled(meeting.headline.as_ref()).unwrap_or("(no summary yet)")
        )
    })
}

pub fn meeting_transcript(meeting: &MeetingTranscript) -> String {
    let field = |name: &str, value: &Option<String>| {
        filled(value.as_ref()).map(|value| format!("{name}: {value}"))
    };
    let list = |name: &str, items: &[String]| {
        (!items.is_empty()).then(|| listing(name, "", items, |item| format!("- {item}")))
    };
    let transcript = filled(meeting.transcript.as_ref()).map_or_else(
        || "(transcript not ready yet)".to_owned(),
        |text| format!("transcript:\n{text}"),
    );
    let parts = [
        Some(format!("meeting {} ({})", meeting.id, meeting.status)),
        field("captured", &meeting.captured_at),
        field("headline", &meeting.headline),
        field("abstract", &meeting.r#abstract),
        list("key points", &meeting.bullets),
        list("action items", &meeting.action_items),
        Some(transcript),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n")
}

pub fn meetings_error(error: &AppError) -> String {
    match error.upstream_status() {
        Some(401 | 403) => "not signed in to the meetings service, or no access to it".to_owned(),
        Some(404) => "that meeting was not found".to_owned(),
        _ => message_or(error, "meetings service error"),
    }
}

pub fn web_media_error(error: &AppError) -> String {
    match error.upstream_status() {
        Some(401 | 403) => "not signed in to the web/media service, or no access to it".to_owned(),
        Some(404) => "that video or playlist was not found".to_owned(),
        // YouTube often throttles transcript requests.
        Some(500..) => "the web/media service is temporarily unavailable (the source may be \
                        rate-limiting) — try again shortly"
            .to_owned(),
        _ => message_or(error, "web/media service unavailable"),
    }
}

fn message_or(error: &AppError, default: &str) -> String {
    match error.to_string() {
        message if message.is_empty() => default.to_owned(),
        message => message,
    }
}

fn numbered(lines: impl Iterator<Item = String>) -> Vec<String> {
    let number = |(index, line)| format!("{}. {line}", index + 1);
    lines.enumerate().map(number).collect()
}

pub fn search_results(results: &[SearchResult]) -> String {
    let lines = numbered(results.iter().map(|result| {
        let title = Some(&result.title).filter(|title| !title.is_empty());
        let line = format!("{} — {}", title.unwrap_or(&result.url), result.url);
        match filled(result.snippet.as_ref()) {
            Some(snippet) => format!("{line}\n   {snippet}"),
            None => line,
        }
    }));
    listing("web results", "no results found", &lines, String::clone)
}

pub fn transcript(transcript: &Transcript) -> String {
    let mut header = format!("transcript for video {}", transcript.video_id);
    if let Some(title) = filled(transcript.title.as_ref()) {
        header += &format!(" — {title}");
    }
    if let Some(lang) = filled(transcript.lang.as_ref()) {
        header += &format!(" [{lang}]");
    }
    if transcript.text.is_empty() {
        return header + "\n(no transcript available)";
    }
    format!("{header}\n\n{}", transcript.text)
}

pub fn playlist(videos: &[PlaylistVideo]) -> String {
    let lines = numbered(videos.iter().map(|video| {
        let title = filled(video.title.as_ref()).unwrap_or(&video.video_id);
        format!("{title} — {}", video.url)
    }));
    listing("playlist videos", "no videos found", &lines, String::clone)
}

pub fn memories(memories: &[AgentMemory]) -> String {
    let empty = "no memories saved for this workspace";
    listing("workspace memories", empty, memories, |memory| {
        format!("- id={} | {}", memory.id, memory.text)
    })
}

pub fn gmail(messages: &[GmailMessage]) -> String {
    listing("gmail results", "no messages found", messages, |message| {
        format!(
            "- id={} | {} — {}: {}",
            message.id, message.subject, message.sender, message.snippet
        )
    })
}

pub fn calendar_events(events: &[CalendarEvent]) -> String {
    let empty = "no events in that window";
    listing("calendar events", empty, events, |event| {
        format!("- {} | {} → {}", event.summary, event.start, event.end)
    })
}

pub fn busy_periods(periods: &[BusyPeriod]) -> String {
    let empty = "no busy periods in that window";
    listing("busy periods", empty, periods, |period| {
        format!("- {} → {}", period.start, period.end)
    })
}

pub fn drive_files(files: &[DriveFile]) -> String {
    listing("drive files", "no files found", files, |file| {
        format!("- id={} | {}", file.id, file.name)
    })
}

fn cut(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// A summary of a run. Its figures go to the document instead.
pub fn python_result(outcome: &CodeExecutionResult, inserted: usize) -> String {
    let status = if outcome.success { "success" } else { "failed" };
    let mut parts = vec![status.to_owned()];
    if !outcome.stdout.trim().is_empty() {
        parts.push(format!("stdout:\n{}", cut(&outcome.stdout, 2000)));
    }
    if let Some(result) = filled(outcome.result.as_ref()).filter(|result| *result != "None") {
        parts.push(format!("result: {}", cut(result, 500)));
    }
    let error = filled(outcome.error.as_ref()).unwrap_or(&outcome.stderr);
    if !outcome.success && !error.trim().is_empty() {
        parts.push(format!("error:\n{}", cut(error.trim(), 1000)));
    }
    let tables = outcome.tables.iter().take(2);
    parts.extend(tables.map(|table| format!("table:\n{}", cut(table, 1500))));
    if inserted > 0 {
        parts.push(format!("inserted {inserted} figure(s) into the document"));
    }
    parts.join("\n")
}
