use crate::Options;
use serde::Serialize;
use serde_json::json;
use std::io::{self, IsTerminal, Write};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn line(text: impl std::fmt::Display) {
    if let Err(error) = writeln!(io::stdout().lock(), "{text}") {
        if error.kind() == io::ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
        eprintln!("Cannot write output: {error}");
        std::process::exit(1);
    }
}

fn cell(value: Option<&str>) -> String {
    value.unwrap_or("—").replace(char::is_control, " ")
}

pub fn table<'a, const N: usize>(
    options: &Options,
    header: [&str; N],
    rows: impl Iterator<Item = [Option<&'a str>; N]>,
) {
    let stdout = io::stdout();
    let color = stdout.is_terminal() && !options.no_color && std::env::var_os("NO_COLOR").is_none();
    let columns = terminal_size::terminal_size_of(&stdout).map_or(80, |(w, _)| usize::from(w.0));
    let mut lines = vec![header.map(String::from)];
    lines.extend(rows.map(|row| row.map(cell)));
    let visible: Vec<_> = (0..N).filter(|&i| !header[i].is_empty()).collect();
    let mut widths: Vec<_> = visible
        .iter()
        .map(|&i| lines.iter().map(|line| line[i].width()).max().unwrap())
        .collect();
    if !options.wide {
        let available = columns.saturating_sub(2 * visible.len().saturating_sub(1));
        while widths.iter().sum::<usize>() > available {
            let Some(width) = widths.iter_mut().max().filter(|w| **w > 3) else {
                break;
            };
            *width -= 1;
        }
    }
    for (index, mut line) in lines.into_iter().enumerate() {
        let mut text = String::new();
        for (i, &column) in visible.iter().enumerate() {
            let value = &mut line[column];
            if value.width() > widths[i] {
                let mut used = 0;
                let end = value
                    .char_indices()
                    .find(|(_, c)| {
                        used += c.width().unwrap_or(0);
                        used >= widths[i]
                    })
                    .map_or(value.len(), |(offset, _)| offset);
                value.truncate(end);
                value.push('…');
            }
            text.push_str(value);
            if i + 1 < visible.len() {
                text.push_str(&" ".repeat(widths[i].saturating_sub(value.width()) + 2));
            }
        }
        if color && index == 0 {
            self::line(format_args!("\x1b[1;36m{text}\x1b[0m"));
        } else {
            self::line(text);
        }
    }
}

#[derive(Serialize)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vendor: Option<fleetop_core::model::Vendor>,
}

impl Error {
    pub fn disabled(error: io::Error) -> Self {
        Self {
            code: "monitoring_disabled",
            ..Self::input(error.to_string())
        }
    }

    pub fn removed(status: &fleetop_core::daemon::Status) -> Vec<Self> {
        status
            .removed
            .iter()
            .map(|alias| Self {
                code: "alias_removed",
                alias: Some(alias.clone()),
                vendor: None,
                message: format!("{alias}: Removed from SSH configuration."),
            })
            .collect()
    }

    pub fn input(message: impl Into<String>) -> Self {
        Self {
            code: "invalid_argument",
            message: message.into(),
            alias: None,
            vendor: None,
        }
    }
}

pub fn failure(command: &str, json: bool, code: u8, errors: &[Error]) -> std::process::ExitCode {
    if json {
        report(command, "error", (), errors);
    } else {
        for error in errors {
            eprintln!("{}", error.message);
        }
        if code == 2 {
            eprintln!("Run fleetop --help for usage.");
        }
    }
    std::process::ExitCode::from(code)
}

pub fn report(command: &str, status: &str, data: impl Serialize, errors: &[Error]) {
    let timestamp = OffsetDateTime::now_utc().format(&Rfc3339).unwrap();
    line(
        json!({"command": command, "timestamp": timestamp, "status": status, "data": data, "errors": errors}),
    );
}
