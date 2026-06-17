use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use rayon::prelude::*;

#[derive(Debug, Clone, PartialEq)]
pub enum IgnoreInstruction {
    File {
        reason: Option<String>,
        src_line: usize,
    },
    Block {
        line: usize,
        col: usize,
        reason: Option<String>,
        src_line: usize,
    },
    Line {
        line: usize,
        reason: Option<String>,
        src_line: usize,
    },
    Range {
        start_line: usize,
        end_line: usize,
        reason: Option<String>,
        src_line: usize,
    },
}

impl IgnoreInstruction {
    pub fn reason(&self) -> Option<&str> {
        match self {
            IgnoreInstruction::File { reason, .. } => reason.as_deref(),
            IgnoreInstruction::Block { reason, .. } => reason.as_deref(),
            IgnoreInstruction::Line { reason, .. } => reason.as_deref(),
            IgnoreInstruction::Range { reason, .. } => reason.as_deref(),
        }
    }

    pub fn src_line(&self) -> usize {
        match self {
            IgnoreInstruction::File { src_line, .. } => *src_line,
            IgnoreInstruction::Block { src_line, .. } => *src_line,
            IgnoreInstruction::Line { src_line, .. } => *src_line,
            IgnoreInstruction::Range { src_line, .. } => *src_line,
        }
    }
}

pub struct FileInstructions {
    pub filepath: PathBuf,
    pub instructions: Vec<IgnoreInstruction>,
}

fn get_instruction_from_line(line: &str) -> Option<(String, Option<String>)> {
    if !line.contains("coverage:ignore") {
        return None;
    }
    let idx = line.find("coverage:ignore")?;
    let prefix = &line[..idx];
    let prefix_trimmed = prefix.trim_end_matches(|c| c == ' ' || c == '\t');
    if !prefix_trimmed.ends_with("//") {
        return None;
    }
    if prefix_trimmed.len() > 2 {
        let before_slashes = prefix_trimmed.as_bytes()[prefix_trimmed.len() - 3];
        if before_slashes != b' ' && before_slashes != b'\t' {
            return None;
        }
    }

    let tail = line[idx + "coverage:ignore".len()..].trim();
    let tokens: Vec<&str> = tail.split_whitespace().collect();
    
    let mut instruction = "block".to_string();
    let mut reason = None;

    for tok in tokens {
        if tok == "file" {
            instruction = "file".to_string();
        } else if tok == "start" {
            instruction = "start".to_string();
        } else if tok == "end" {
            instruction = "end".to_string();
        } else if tok.starts_with("reason=") {
            reason = Some(tok["reason=".len()..].to_string());
        }
    }

    Some((instruction, reason))
}

pub fn read_instructions_from_file<P: AsRef<Path>>(
    path: P,
    is_go: bool,
) -> Result<Vec<IgnoreInstruction>, io::Error> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut instructions = Vec::new();
    
    let mut line_number = 1;
    let mut pending_block = false;
    let mut pending_reason = None;
    let mut pending_src_line = 0;

    let mut pending_range_start = None;

    for line in reader.lines() {
        let line_txt = line?;
        if let Some((instr_type, reason)) = get_instruction_from_line(&line_txt) {
            match instr_type.as_str() {
                "file" => {
                    instructions.push(IgnoreInstruction::File {
                        reason,
                        src_line: line_number,
                    });
                }
                "start" => {
                    pending_range_start = Some((line_number + 1, reason, line_number));
                }
                "end" => {
                    if let Some((start_line, r, src_l)) = pending_range_start.take() {
                        instructions.push(IgnoreInstruction::Range {
                            start_line,
                            end_line: line_number,
                            reason: r,
                            src_line: src_l,
                        });
                    }
                }
                "block" => {
                    if is_go {
                        pending_block = true;
                        pending_reason = reason;
                        pending_src_line = line_number;
                    } else {
                        instructions.push(IgnoreInstruction::Line {
                            line: line_number + 1,
                            reason,
                            src_line: line_number,
                        });
                    }
                }
                _ => {}
            }
        } else if is_go && pending_block {
            let col_start = line_txt.len() - line_txt.trim_start().len() + 1;
            instructions.push(IgnoreInstruction::Block {
                line: line_number,
                col: col_start,
                reason: pending_reason.take(),
                src_line: pending_src_line,
            });
            pending_block = false;
            pending_src_line = 0;
        }
        line_number += 1;
    }

    if let Some((start_line, r, src_l)) = pending_range_start {
        instructions.push(IgnoreInstruction::Range {
            start_line,
            end_line: line_number - 1,
            reason: r,
            src_line: src_l,
        });
    }

    Ok(instructions)
}

pub fn scan_source_dir<P: AsRef<Path>>(
    root: P,
    is_go: bool,
    verbose: bool,
) -> Result<Vec<FileInstructions>, Box<dyn std::error::Error>> {
    let root = root.as_ref();
    let mut files_to_scan = Vec::new();

    for entry in WalkDir::new(root) {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type().is_file() {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let should_scan = if is_go {
                ext == "go"
            } else {
                ext == "rs"
            };
            if should_scan {
                files_to_scan.push(path.to_path_buf());
            }
        }
    }

    if verbose {
        println!("Found {} source files to scan", files_to_scan.len());
    }

    let results: Vec<FileInstructions> = files_to_scan
        .into_par_iter()
        .filter_map(|path| {
            let content = std::fs::read(&path).ok()?;
            if !content.windows(15).any(|w| w == b"coverage:ignore") {
                return None;
            }
            let instructions = read_instructions_from_file(&path, is_go).ok()?;
            if instructions.is_empty() {
                None
            } else {
                Some(FileInstructions {
                    filepath: path,
                    instructions,
                })
            }
        })
        .collect();

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_instruction_from_line() {
        assert_eq!(
            get_instruction_from_line("//coverage:ignore"),
            Some(("block".to_string(), None))
        );
        assert_eq!(
            get_instruction_from_line("// coverage:ignore"),
            Some(("block".to_string(), None))
        );
        assert_eq!(
            get_instruction_from_line("//coverage:ignore file"),
            Some(("file".to_string(), None))
        );
        assert_eq!(
            get_instruction_from_line("//coverage:ignore start reason=unreachable"),
            Some(("start".to_string(), Some("unreachable".to_string())))
        );
        assert_eq!(
            get_instruction_from_line("//coverage:ignore reason=impossible-error"),
            Some(("block".to_string(), Some("impossible-error".to_string())))
        );
        assert_eq!(
            get_instruction_from_line("x := foo() //coverage:ignore reason=impossible-error"),
            Some(("block".to_string(), Some("impossible-error".to_string())))
        );
        assert_eq!(get_instruction_from_line("some other comment"), None);
        assert_eq!(get_instruction_from_line(""), None);
        assert_eq!(get_instruction_from_line("s := \"coverage:ignore\""), None);
        assert_eq!(get_instruction_from_line("var re = regexp.MustCompile(`//coverage:ignore`)"), None);
    }

    #[test]
    fn test_read_instructions_from_file_go() {
        let temp_dir = std::env::temp_dir();
        let file_path = temp_dir.join("test_src.go");
        let content = "package foo\n\n//coverage:ignore reason=unreachable\nfunc unreachable() {\n\tpanic(\"unreachable\")\n}\n\n//coverage:ignore file reason=generated\n";
        std::fs::write(&file_path, content).unwrap();

        let instrs = read_instructions_from_file(&file_path, true).unwrap();
        let _ = std::fs::remove_file(&file_path);

        assert_eq!(instrs.len(), 2);
        assert_eq!(
            instrs[0],
            IgnoreInstruction::Block {
                line: 4,
                col: 1,
                reason: Some("unreachable".to_string()),
                src_line: 3
            }
        );
        assert_eq!(
            instrs[1],
            IgnoreInstruction::File {
                reason: Some("generated".to_string()),
                src_line: 8
            }
        );
    }

    #[test]
    fn test_read_instructions_from_file_lcov_rust() {
        let temp_dir = std::env::temp_dir();
        let file_path = temp_dir.join("test_src.rs");
        let content = "fn main() {\n    //coverage:ignore\n    println!(\"foo\");\n\n    //coverage:ignore start reason=test\n    println!(\"bar\");\n    //coverage:ignore end\n}";
        std::fs::write(&file_path, content).unwrap();

        let instrs = read_instructions_from_file(&file_path, false).unwrap();
        let _ = std::fs::remove_file(&file_path);

        assert_eq!(instrs.len(), 2);
        assert_eq!(
            instrs[0],
            IgnoreInstruction::Line {
                line: 3,
                reason: None,
                src_line: 2
            }
        );
        assert_eq!(
            instrs[1],
            IgnoreInstruction::Range {
                start_line: 6,
                end_line: 7,
                reason: Some("test".to_string()),
                src_line: 5
            }
        );
    }
}

