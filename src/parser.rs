use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct GoBlock {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub num_stmt: usize,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct GoProfile {
    pub file_name: String,
    pub blocks: Vec<GoBlock>,
}

#[derive(Debug, Clone)]
pub struct LcovFile {
    pub source_file: String,
    pub records: Vec<LcovRecord>,
}

#[derive(Debug, Clone)]
pub enum LcovRecord {
    Sf(String),
    Da { line: usize, count: usize },
    Brda { line: usize, block: String, branch: String, taken: String },
    Fn { line: usize, name: String },
    Fnda { count: usize, name: String },
    Lf(usize),
    Lh(usize),
    Fnf(usize),
    Fnh(usize),
    Other(String),
}

#[derive(Debug, Clone)]
pub enum CoverageReport {
    Go {
        profiles: Vec<GoProfile>,
        mode_line: String,
    },
    Lcov(Vec<LcovFile>),
}

pub fn parse_go_profile(content: &str) -> Result<(Vec<GoProfile>, String), Box<dyn std::error::Error>> {
    let mut lines = content.lines();
    let mode_line = lines.next().ok_or("Empty profile")?.to_string();
    if !mode_line.starts_with("mode:") {
        return Err("Invalid Go coverprofile mode".into());
    }

    let mut profiles_map: HashMap<String, Vec<GoBlock>> = HashMap::new();

    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 3 {
            return Err(format!("Invalid coverprofile line: {}", line).into());
        }
        let file_range: Vec<&str> = parts[0].split(':').collect();
        if file_range.len() != 2 {
            return Err(format!("Invalid file range: {}", parts[0]).into());
        }
        let file_name = file_range[0].to_string();
        let range_parts: Vec<&str> = file_range[1].split(',').collect();
        if range_parts.len() != 2 {
            return Err(format!("Invalid range: {}", file_range[1]).into());
        }
        let start_parts: Vec<&str> = range_parts[0].split('.').collect();
        let end_parts: Vec<&str> = range_parts[1].split('.').collect();
        if start_parts.len() != 2 || end_parts.len() != 2 {
            return Err(format!("Invalid range coordinates: {}", file_range[1]).into());
        }

        let start_line = start_parts[0].parse()?;
        let start_col = start_parts[1].parse()?;
        let end_line = end_parts[0].parse()?;
        let end_col = end_parts[1].parse()?;
        let num_stmt = parts[1].parse()?;
        let count = parts[2].parse()?;

        profiles_map.entry(file_name).or_default().push(GoBlock {
            start_line,
            start_col,
            end_line,
            end_col,
            num_stmt,
            count,
        });
    }

    let is_set_mode = mode_line == "mode: set";
    let mut profiles = Vec::new();

    for (file_name, blocks) in profiles_map {
        let mut sorted_blocks = blocks;
        sorted_blocks.sort_by(|a, b| {
            if a.start_line != b.start_line {
                a.start_line.cmp(&b.start_line)
            } else {
                a.start_col.cmp(&b.start_col)
            }
        });

        let mut merged = Vec::new();
        if !sorted_blocks.is_empty() {
            let mut last = sorted_blocks[0].clone();
            for b in sorted_blocks.into_iter().skip(1) {
                if b.start_line == last.start_line
                    && b.start_col == last.start_col
                    && b.end_line == last.end_line
                    && b.end_col == last.end_col
                {
                    if b.num_stmt != last.num_stmt {
                        return Err(format!(
                            "inconsistent NumStmt: changed from {} to {}",
                            last.num_stmt, b.num_stmt
                        )
                        .into());
                    }
                    if is_set_mode {
                        last.count |= b.count;
                    } else {
                        last.count += b.count;
                    }
                } else {
                    merged.push(last);
                    last = b;
                }
            }
            merged.push(last);
        }

        profiles.push(GoProfile {
            file_name,
            blocks: merged,
        });
    }

    profiles.sort_by(|a, b| a.file_name.cmp(&b.file_name));

    Ok((profiles, mode_line))
}

pub fn write_go_profile(profiles: &[GoProfile], mode_line: &str) -> String {
    let mut out = String::new();
    out.push_str(mode_line);
    out.push('\n');
    for profile in profiles {
        for block in &profile.blocks {
            out.push_str(&format!(
                "{}:{}.{},{}.{} {} {}\n",
                profile.file_name,
                block.start_line,
                block.start_col,
                block.end_line,
                block.end_col,
                block.num_stmt,
                block.count
            ));
        }
    }
    out
}

pub fn parse_lcov(content: &str) -> Result<Vec<LcovFile>, Box<dyn std::error::Error>> {
    let mut files = Vec::new();
    let mut current_file: Option<LcovFile> = None;

    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if line.starts_with("SF:") {
            let path = line["SF:".len()..].to_string();
            current_file = Some(LcovFile {
                source_file: path.clone(),
                records: vec![LcovRecord::Sf(path)],
            });
        } else if line == "end_of_record" {
            if let Some(mut file) = current_file.take() {
                file.records.push(LcovRecord::Other("end_of_record".to_string()));
                files.push(file);
            }
        } else if let Some(ref mut file) = current_file {
            if line.starts_with("DA:") {
                let parts: Vec<&str> = line["DA:".len()..].split(',').collect();
                if parts.len() == 2 {
                    let l: usize = parts[0].parse()?;
                    let c: usize = parts[1].parse()?;
                    file.records.push(LcovRecord::Da { line: l, count: c });
                } else {
                    file.records.push(LcovRecord::Other(line.to_string()));
                }
            } else if line.starts_with("BRDA:") {
                let parts: Vec<&str> = line["BRDA:".len()..].split(',').collect();
                if parts.len() == 4 {
                    let l: usize = parts[0].parse()?;
                    let block = parts[1].to_string();
                    let branch = parts[2].to_string();
                    let taken = parts[3].to_string();
                    file.records.push(LcovRecord::Brda {
                        line: l,
                        block,
                        branch,
                        taken,
                    });
                } else {
                    file.records.push(LcovRecord::Other(line.to_string()));
                }
            } else if line.starts_with("FN:") {
                let parts: Vec<&str> = line["FN:".len()..].split(',').collect();
                if parts.len() == 2 {
                    let l: usize = parts[0].parse()?;
                    let name = parts[1].to_string();
                    file.records.push(LcovRecord::Fn { line: l, name });
                } else {
                    file.records.push(LcovRecord::Other(line.to_string()));
                }
            } else if line.starts_with("FNDA:") {
                let parts: Vec<&str> = line["FNDA:".len()..].split(',').collect();
                if parts.len() == 2 {
                    let c: usize = parts[0].parse()?;
                    let name = parts[1].to_string();
                    file.records.push(LcovRecord::Fnda { count: c, name });
                } else {
                    file.records.push(LcovRecord::Other(line.to_string()));
                }
            } else if line.starts_with("LF:") {
                let val: usize = line["LF:".len()..].parse()?;
                file.records.push(LcovRecord::Lf(val));
            } else if line.starts_with("LH:") {
                let val: usize = line["LH:".len()..].parse()?;
                file.records.push(LcovRecord::Lh(val));
            } else if line.starts_with("FNF:") {
                let val: usize = line["FNF:".len()..].parse()?;
                file.records.push(LcovRecord::Fnf(val));
            } else if line.starts_with("FNH:") {
                let val: usize = line["FNH:".len()..].parse()?;
                file.records.push(LcovRecord::Fnh(val));
            } else {
                file.records.push(LcovRecord::Other(line.to_string()));
            }
        }
    }

    Ok(files)
}

pub fn write_lcov(files: &[LcovFile]) -> String {
    let mut out = String::new();
    for file in files {
        for record in &file.records {
            match record {
                LcovRecord::Sf(path) => out.push_str(&format!("SF:{}\n", path)),
                LcovRecord::Da { line, count } => out.push_str(&format!("DA:{},{}\n", line, count)),
                LcovRecord::Brda { line, block, branch, taken } => {
                    out.push_str(&format!("BRDA:{},{},{},{}\n", line, block, branch, taken));
                }
                LcovRecord::Fn { line, name } => out.push_str(&format!("FN:{},{}\n", line, name)),
                LcovRecord::Fnda { count, name } => out.push_str(&format!("FNDA:{},{}\n", count, name)),
                LcovRecord::Lf(val) => out.push_str(&format!("LF:{}\n", val)),
                LcovRecord::Lh(val) => out.push_str(&format!("LH:{}\n", val)),
                LcovRecord::Fnf(val) => out.push_str(&format!("FNF:{}\n", val)),
                LcovRecord::Fnh(val) => out.push_str(&format!("FNH:{}\n", val)),
                LcovRecord::Other(raw) => out.push_str(&format!("{}\n", raw)),
            }
        }
    }
    out
}

pub fn detect_and_parse_report(content: &str) -> Result<CoverageReport, Box<dyn std::error::Error>> {
    if content.starts_with("mode:") {
        let (profiles, mode_line) = parse_go_profile(content)?;
        Ok(CoverageReport::Go { profiles, mode_line })
    } else {
        let files = parse_lcov(content)?;
        Ok(CoverageReport::Lcov(files))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_go_coverprofile_roundtrip() {
        let content = "mode: count\ngithub.com/user/project/main.go:10.14,12.2 1 0\ngithub.com/user/project/main.go:14.5,16.10 2 5\n";
        let report = detect_and_parse_report(content).unwrap();
        
        if let CoverageReport::Go { profiles, mode_line } = report {
            assert_eq!(mode_line, "mode: count");
            assert_eq!(profiles.len(), 1);
            assert_eq!(profiles[0].file_name, "github.com/user/project/main.go");
            assert_eq!(profiles[0].blocks.len(), 2);
            assert_eq!(profiles[0].blocks[0].start_line, 10);
            assert_eq!(profiles[0].blocks[0].count, 0);
            assert_eq!(profiles[0].blocks[1].start_line, 14);
            assert_eq!(profiles[0].blocks[1].count, 5);

            let rewritten = write_go_profile(&profiles, &mode_line);
            assert!(rewritten.starts_with("mode: count\n"));
            assert!(rewritten.contains("github.com/user/project/main.go:10.14,12.2 1 0\n"));
            assert!(rewritten.contains("github.com/user/project/main.go:14.5,16.10 2 5\n"));
        } else {
            panic!("Expected Go report");
        }
    }

    #[test]
    fn test_lcov_roundtrip() {
        let content = "SF:/repo/src/lib.rs\nFN:5,foo\nFNDA:0,foo\nDA:5,0\nDA:6,1\nLF:2\nLH:1\nend_of_record\n";
        let report = detect_and_parse_report(content).unwrap();
        
        if let CoverageReport::Lcov(files) = report {
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].source_file, "/repo/src/lib.rs");
            
            let rewritten = write_lcov(&files);
            assert_eq!(rewritten, content);
        } else {
            panic!("Expected Lcov report");
        }
    }
}

