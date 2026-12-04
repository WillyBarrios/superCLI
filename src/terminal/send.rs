//! Hands a console result over to a coding agent CLI.
//!
//! The content goes into a file inside the project and the agent only receives a
//! short prompt pointing at it, which avoids shell quoting of arbitrary output.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const CONTEXT_DIR: &str = ".supercli";
const FILE_PREFIX: &str = "consola-";
const MAX_CONTEXT_FILES: usize = 10;

pub const DEFAULT_INSTRUCTION: &str =
    "Analiza el resultado de este comando y ayúdame a resolver cualquier problema.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTarget {
    Claude,
    Antigravity,
    Codex,
}

impl AgentTarget {
    pub const ALL: [AgentTarget; 3] = [Self::Claude, Self::Antigravity, Self::Codex];

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Antigravity => "Antigravity",
            Self::Codex => "Codex",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Antigravity => "agy",
            Self::Codex => "codex",
        }
    }

    pub fn from_command(command: &str) -> Option<Self> {
        let program = command.split_whitespace().next()?;
        Self::ALL.into_iter().find(|t| t.program() == program)
    }

    /// Command that starts an interactive session with `prompt` already submitted.
    /// `prompt` must not contain quotes or shell metacharacters.
    pub fn launch_command(self, prompt: &str) -> String {
        match self {
            Self::Antigravity => format!("{} -i \"{prompt}\"", self.program()),
            _ => format!("{} \"{prompt}\"", self.program()),
        }
    }
}

pub fn prompt_for(relative_path: &str) -> String {
    format!("Lee el archivo {relative_path} y sigue las instrucciones que contiene")
}

/// A code fence longer than any backtick run inside `text`.
fn fence_for(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat((longest + 1).max(3))
}

fn context_markdown(instruction: &str, command: Option<&str>, output: &str) -> String {
    let mut doc = format!("# Instrucciones\n\n{}\n", instruction.trim());
    if let Some(command) = command {
        let fence = fence_for(command);
        doc.push_str(&format!(
            "\n# Comando ejecutado\n\n{fence}text\n{command}\n{fence}\n"
        ));
    }
    let fence = fence_for(output);
    doc.push_str(&format!("\n# Resultado\n\n{fence}text\n{output}\n{fence}\n"));
    doc
}

/// Writes the context file and returns its path relative to `root`.
pub fn write_context(
    root: &Path,
    instruction: &str,
    command: Option<&str>,
    output: &str,
) -> io::Result<String> {
    let dir = root.join(CONTEXT_DIR);
    fs::create_dir_all(&dir)?;

    // Console output may hold secrets: keep the folder out of version control.
    let gitignore = dir.join(".gitignore");
    if !gitignore.exists() {
        fs::write(gitignore, "*\n")?;
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let name = format!("{FILE_PREFIX}{stamp}.md");
    fs::write(dir.join(&name), context_markdown(instruction, command, output))?;
    prune_old_files(&dir);

    Ok(format!("{CONTEXT_DIR}/{name}"))
}

fn prune_old_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(FILE_PREFIX) && n.ends_with(".md"))
        })
        .collect();
    files.sort();
    let excess = files.len().saturating_sub(MAX_CONTEXT_FILES);
    for old in files.into_iter().take(excess) {
        let _ = fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_launch_commands() {
        assert_eq!(AgentTarget::Claude.launch_command("hola"), "claude \"hola\"");
        assert_eq!(AgentTarget::Codex.launch_command("hola"), "codex \"hola\"");
        assert_eq!(AgentTarget::Antigravity.launch_command("hola"), "agy -i \"hola\"");
        assert_eq!(AgentTarget::from_command("agy"), Some(AgentTarget::Antigravity));
        assert_eq!(AgentTarget::from_command("gemini"), None);
    }

    #[test]
    fn writes_ignored_context_file_and_prunes_old_ones() {
        let root = std::env::temp_dir().join(format!("supercli-test-{}", std::process::id()));
        let dir = root.join(CONTEXT_DIR);
        fs::create_dir_all(&dir).unwrap();
        for n in 0..15 {
            fs::write(dir.join(format!("{FILE_PREFIX}000{n:02}.md")), "x").unwrap();
        }

        let path = write_context(&root, "revisa", Some("PS> dir"), "a ``` b").unwrap();
        let text = fs::read_to_string(root.join(path)).unwrap();
        assert!(text.contains("PS> dir"));
        assert!(text.contains("````text\na ``` b\n````"));
        assert_eq!(fs::read_to_string(dir.join(".gitignore")).unwrap(), "*\n");
        // Ten context files plus the .gitignore.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), MAX_CONTEXT_FILES + 1);

        fs::remove_dir_all(root).unwrap();
    }
}
