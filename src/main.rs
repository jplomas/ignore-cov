use clap::Parser;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Instant;

mod config;
mod matcher;
mod parser;
mod scanner;

use matcher::PatternMatcher;
use parser::{LcovFile, LcovRecord, CoverageReport};
use scanner::{FileInstructions, IgnoreInstruction};

#[derive(Parser, Debug)]
#[command(name = "ignore-cov", version = env!("CARGO_PKG_VERSION"), about = "Exclude ignored code blocks from code coverage output reports")]
struct Args {
    #[arg(short, long, help = "Input coverage file path")]
    file: String,

    #[arg(short, long, help = "Output coverage file path (defaults to overwriting input file)")]
    output: Option<String>,

    #[arg(short, long, help = "Project root folder (defaults to current working directory)")]
    root: Option<String>,

    #[arg(short, long, help = "Verbose output")]
    verbose: bool,

    #[arg(short = 'e', long = "ignore-empty", help = "Ignore empty functions (functions with 0 statements)")]
    ignore_empty: bool,

    #[arg(short = 'g', long = "exclude-globs", help = "Comma-separated glob patterns to exclude (e.g. '**/test/**,**/*_gen.go')")]
    exclude_globs: Option<String>,

    #[arg(short = 'x', long = "exclude-regex", help = "Comma-separated regex patterns to exclude")]
    exclude_regex: Option<String>,

    #[arg(short, long, help = "Path to reasons config YAML file (defaults to .coverage-reasons.yml in root)")]
    config: Option<String>,

    #[arg(long = "require-reason", help = "Fail if any coverage:ignore directive is missing a reason tag")]
    require_reason: bool,
}

struct ReasonViolation {
    filepath: String,
    line: usize,
    message: String,
}

fn get_go_module_info(root: &Path) -> Option<(String, PathBuf)> {
    let mut current = root.to_path_buf();
    loop {
        let go_mod_path = current.join("go.mod");
        if go_mod_path.exists() {
            if let Ok(content) = fs::read_to_string(go_mod_path) {
                for line in content.lines() {
                    let trimmed = line.trim();
                    if trimmed.starts_with("module ") {
                        let module_name = trimmed["module ".len()..].trim().to_string();
                        return Some((module_name, current));
                    }
                }
            }
        }
        if let Some(parent) = current.parent() {
            current = parent.to_path_buf();
        } else {
            break;
        }
    }
    None
}

fn main() {
    let args = Args::parse();
    let start_time = Instant::now();

    // 1. Determine root folder
    let root = match args.root {
        Some(r) => PathBuf::from(r),
        None => match std::env::current_dir() {
            Ok(cwd) => cwd,
            Err(e) => {
                eprintln!("Error getting current working directory: {}", e);
                process::exit(1);
            }
        },
    };
    let root = match fs::canonicalize(&root) {
        Ok(abs_path) => abs_path,
        Err(_) => root, // fallback to non-canonical if it doesn't exist yet
    };

    if args.verbose {
        println!("Module root: {}", root.display());
    }

    // 2. Read input coverage file
    let coverage_content = match fs::read_to_string(&args.file) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error reading coverage file '{}': {}", args.file, e);
            process::exit(1);
        }
    };

    // 3. Detect and parse report
    let mut report = match parser::detect_and_parse_report(&coverage_content) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error parsing coverage report: {}", e);
            process::exit(1);
        }
    };

    let is_go = matches!(report, CoverageReport::Go { .. });

    // 4. Configure Pattern Matcher
    let pattern_matcher = if args.exclude_globs.is_some() || args.exclude_regex.is_some() {
        let globs = args.exclude_globs.clone().unwrap_or_default();
        let regexes = args.exclude_regex.clone().unwrap_or_default();
        match PatternMatcher::new(&globs, &regexes, root.clone()) {
            Ok(pm) => {
                if args.verbose {
                    println!("Pattern matcher initialized");
                }
                Some(pm)
            }
            Err(e) => {
                eprintln!("Error building pattern matcher: {}", e);
                process::exit(1);
            }
        }
    } else {
        None
    };

    // 5. Scan source directory for comments
    let scan_start = Instant::now();
    let ignore_coverages = match scanner::scan_source_dir(&root, is_go, args.verbose) {
        Ok(ic) => ic,
        Err(e) => {
            eprintln!("Error scanning source directory: {}", e);
            process::exit(1);
        }
    };
    if args.verbose {
        println!("Scanned source files in {:?}", scan_start.elapsed());
    }

    // 6. Reasons validation
    let config_path = args.config.clone().unwrap_or_else(|| {
        root.join(".coverage-reasons.yml").to_string_lossy().to_string()
    });
    let config_path = Path::new(&config_path);

    let mut valid_reasons = None;
    let mut config_loaded = false;

    if config_path.exists() {
        match config::load_config(config_path) {
            Ok(cfg) => {
                valid_reasons = Some(cfg.to_set());
                config_loaded = true;
                if args.verbose {
                    println!("Loaded reasons config from {}", config_path.display());
                }
            }
            Err(e) => {
                eprintln!("Error loading reasons config: {}", e);
                process::exit(1);
            }
        }
    } else if args.config.is_some() {
        eprintln!("Config file not found: {}", config_path.display());
        process::exit(1);
    }

    if args.require_reason && !config_loaded {
        eprintln!("--require-reason requires a config file (use --config or create .coverage-reasons.yml)");
        process::exit(1);
    }

    // Filter ignore coverages that match pattern exclusions before validating reasons
    let filtered_instructions: Vec<&FileInstructions> = ignore_coverages
        .iter()
        .filter(|ic| {
            if let Some(ref pm) = pattern_matcher {
                pm.matches_file(&ic.filepath).is_none()
            } else {
                true
            }
        })
        .collect();

    // Convert to the validation helper format
    let validation_targets: Vec<FileInstructions> = filtered_instructions
        .into_iter()
        .map(|fi| FileInstructions {
            filepath: fi.filepath.clone(),
            instructions: fi.instructions.clone(),
        })
        .collect();

    if config_loaded || args.require_reason {
        let violations = validate_reasons(&validation_targets, valid_reasons.as_ref(), args.require_reason);
        if !violations.is_empty() {
            for v in violations {
                eprintln!("{}:{}: {}", v.filepath, v.line, v.message);
            }
            process::exit(1);
        }
    }

    // Map file instructions for fast lookup by canonical absolute path
    let mut ignore_map: HashMap<PathBuf, &Vec<IgnoreInstruction>> = HashMap::new();
    for ic in &ignore_coverages {
        if let Ok(abs_path) = fs::canonicalize(&ic.filepath) {
            ignore_map.insert(abs_path, &ic.instructions);
        } else {
            ignore_map.insert(ic.filepath.clone(), &ic.instructions);
        }
    }

    let mut comment_exclusions = 0;
    let mut pattern_exclusions = 0;
    let mut empty_functions = 0;

    // 7. Apply exclusions
    match &mut report {
        CoverageReport::Go { profiles, mode_line: _ } => {
            let go_module_info = get_go_module_info(&root);
            if args.verbose {
                if let Some((ref m, ref r)) = go_module_info {
                    println!("Detected Go module path: {} at {}", m, r.display());
                }
            }


            for profile in profiles {
                // Resolve path using mod path prefix
                let mut resolved_path = PathBuf::from(&profile.file_name);
                if let Some((ref mod_path, ref mod_root)) = go_module_info {
                    if profile.file_name.starts_with(mod_path) {
                        let rel = &profile.file_name[mod_path.len()..];
                        let rel = rel.trim_start_matches('/');
                        resolved_path = mod_root.join(rel);
                    }
                }
                let resolved_path = match fs::canonicalize(&resolved_path) {
                    Ok(p) => p,
                    Err(_) => resolved_path,
                };


                // Check patterns first
                if let Some(ref pm) = pattern_matcher {
                    if let Some(matched_by) = pm.matches_file(&resolved_path) {
                        if args.verbose {
                            println!("Excluding file {} via {}", profile.file_name, matched_by);
                        }
                        for block in &mut profile.blocks {
                            if block.count == 0 {
                                block.count = 1;
                            }
                        }
                        pattern_exclusions += 1;
                        continue;
                    }
                }

                // Check comment exclusions
                if let Some(instructions) = ignore_map.get(&resolved_path) {
                    let mut file_ignored = false;
                    for inst in *instructions {
                        if matches!(inst, IgnoreInstruction::File { .. }) {
                            file_ignored = true;
                            break;
                        }
                    }

                    if file_ignored {
                        if args.verbose {
                            println!("Excluding entire file {} via comment", profile.file_name);
                        }
                        for block in &mut profile.blocks {
                            if block.count == 0 {
                                block.count = 1;
                            }
                        }
                        comment_exclusions += 1;
                    } else {
                        let mut block_comments = 0;
                        for inst in *instructions {
                            if let IgnoreInstruction::Block { line, col, .. } = inst {
                                let ig_pos = line * 100000 + col;
                                for block in &mut profile.blocks {
                                    let block_start = block.start_line * 100000 + block.start_col;
                                    let block_end = block.end_line * 100000 + block.end_col;
                                    if ig_pos >= block_start && ig_pos < block_end {
                                        if block.count == 0 {
                                            block.count = 1;
                                            block_comments += 1;
                                            if args.verbose {
                                                println!(
                                                    "Setting coverage block [{}.{}] => [{}.{}] count to 1 for {}",
                                                    block.start_line, block.start_col, block.end_line, block.end_col, profile.file_name
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if block_comments > 0 {
                            comment_exclusions += 1;
                        }
                    }
                }

                // Handle empty functions if option is set
                if args.ignore_empty {
                    for block in &mut profile.blocks {
                        if block.num_stmt == 0 {
                            block.num_stmt = 1;
                            block.count = 1;
                            empty_functions += 1;
                            if args.verbose {
                                println!(
                                    "Setting empty function to covered for {}:{}.{}",
                                    profile.file_name, block.start_line, block.start_col
                                );
                            }
                        }
                    }
                }
            }
        }
        CoverageReport::Lcov(files) => {
            for file in files {
                let sf_path = Path::new(&file.source_file);
                let resolved_path = if sf_path.is_absolute() {
                    sf_path.to_path_buf()
                } else {
                    root.join(sf_path)
                };
                let resolved_path = match fs::canonicalize(&resolved_path) {
                    Ok(p) => p,
                    Err(_) => resolved_path,
                };

                // Check patterns first
                if let Some(ref pm) = pattern_matcher {
                    if let Some(matched_by) = pm.matches_file(&resolved_path) {
                        if args.verbose {
                            println!("Excluding LCOV file {} via {}", file.source_file, matched_by);
                        }
                        
                        // Exclude entire file
                        for record in &mut file.records {
                            match record {
                                LcovRecord::Da { count, .. } => *count = std::cmp::max(*count, 1),
                                LcovRecord::Brda { taken, .. } => {
                                    if taken == "-" {
                                        *taken = "1".to_string();
                                    }
                                }
                                LcovRecord::Fnda { count, .. } => *count = std::cmp::max(*count, 1),
                                _ => {}
                            }
                        }
                        
                        // Recalculate LH and FNH
                        recalculate_lcov_totals(file);
                        pattern_exclusions += 1;
                        continue;
                    }
                }

                // Check comments
                if let Some(instructions) = ignore_map.get(&resolved_path) {
                    let mut file_ignored = false;
                    for inst in *instructions {
                        if matches!(inst, IgnoreInstruction::File { .. }) {
                            file_ignored = true;
                            break;
                        }
                    }

                    if file_ignored {
                        if args.verbose {
                            println!("Excluding entire LCOV file {} via comment", file.source_file);
                        }
                        for record in &mut file.records {
                            match record {
                                LcovRecord::Da { count, .. } => *count = std::cmp::max(*count, 1),
                                LcovRecord::Brda { taken, .. } => {
                                    if taken == "-" {
                                        *taken = "1".to_string();
                                    }
                                }
                                LcovRecord::Fnda { count, .. } => *count = std::cmp::max(*count, 1),
                                _ => {}
                            }
                        }
                        recalculate_lcov_totals(file);
                        comment_exclusions += 1;
                    } else {
                        // Gather ignored line numbers
                        let mut ignored_lines = HashSet::new();
                        for inst in *instructions {
                            match inst {
                                IgnoreInstruction::Line { line, .. } => {
                                    ignored_lines.insert(*line);
                                }
                                IgnoreInstruction::Range { start_line, end_line, .. } => {
                                    for l in *start_line..=*end_line {
                                        ignored_lines.insert(l);
                                    }
                                }
                                _ => {}
                            }
                        }

                        if !ignored_lines.is_empty() {
                            let mut modified = false;
                            
                            // Map function name to starting line
                            let mut func_lines = HashMap::new();
                            for record in &file.records {
                                if let LcovRecord::Fn { line, name } = record {
                                    func_lines.insert(name.clone(), *line);
                                }
                            }

                            for record in &mut file.records {
                                match record {
                                    LcovRecord::Da { line, count } => {
                                        if ignored_lines.contains(line) && *count == 0 {
                                            *count = 1;
                                            modified = true;
                                            if args.verbose {
                                                println!("Setting LCOV line {} coverage count to 1 for {}", line, file.source_file);
                                            }
                                        }
                                    }
                                    LcovRecord::Brda { line, taken, .. } => {
                                        if ignored_lines.contains(line) && taken == "-" {
                                            *taken = "1".to_string();
                                            modified = true;
                                            if args.verbose {
                                                println!("Setting LCOV branch at line {} to covered for {}", line, file.source_file);
                                            }
                                        }
                                    }
                                    LcovRecord::Fnda { count, name } => {
                                        if let Some(f_line) = func_lines.get(name) {
                                            if ignored_lines.contains(f_line) && *count == 0 {
                                                *count = 1;
                                                modified = true;
                                                if args.verbose {
                                                    println!("Setting LCOV function {} to covered for {}", name, file.source_file);
                                                }
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }

                            if modified {
                                recalculate_lcov_totals(file);
                                comment_exclusions += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    // 8. Write outputs
    let output_path = args.output.clone().unwrap_or(args.file);
    let output_content = match report {
        CoverageReport::Go { ref profiles, ref mode_line } => parser::write_go_profile(profiles, mode_line),
        CoverageReport::Lcov(ref files) => parser::write_lcov(files),
    };

    if let Err(e) = fs::write(&output_path, output_content) {
        eprintln!("Error writing updated coverage file '{}': {}", output_path, e);
        process::exit(1);
    }

    if args.verbose {
        println!("Coverage exclusion processing completed");
        println!("  - {} profiles excluded by comments", comment_exclusions);
        println!("  - {} profiles excluded by patterns", pattern_exclusions);
        if args.ignore_empty {
            println!("  - {} empty functions marked as covered", empty_functions);
        }
        println!("Finished in {:?}", start_time.elapsed());
    }
}

fn recalculate_lcov_totals(file: &mut LcovFile) {
    let mut lines_instrumented = 0;
    let mut lines_hit = 0;
    let mut funcs_instrumented = 0;
    let mut funcs_hit = 0;

    for record in &file.records {
        match record {
            LcovRecord::Da { count, .. } => {
                lines_instrumented += 1;
                if *count > 0 {
                    lines_hit += 1;
                }
            }
            LcovRecord::Fnda { count, .. } => {
                if *count > 0 {
                    funcs_hit += 1;
                }
            }
            LcovRecord::Fn { .. } => {
                funcs_instrumented += 1;
            }
            _ => {}
        }
    }

    for record in &mut file.records {
        match record {
            LcovRecord::Lf(val) => *val = lines_instrumented,
            LcovRecord::Lh(val) => *val = lines_hit,
            LcovRecord::Fnf(val) => *val = funcs_instrumented,
            LcovRecord::Fnh(val) => *val = funcs_hit,
            _ => {}
        }
    }
}

fn validate_reasons(
    file_instructions: &[FileInstructions],
    valid_reasons: Option<&HashSet<String>>,
    require_reason: bool,
) -> Vec<ReasonViolation> {
    let mut violations = Vec::new();
    for fi in file_instructions {
        let filepath_str = fi.filepath.to_string_lossy().to_string();
        for inst in &fi.instructions {
            let reason = inst.reason();
            let src_line = inst.src_line();
            
            if require_reason && (reason.is_none() || reason.unwrap().is_empty()) {
                violations.push(ReasonViolation {
                    filepath: filepath_str.clone(),
                    line: src_line,
                    message: "coverage:ignore missing required reason tag".to_string(),
                });
            } else if let Some(r) = reason {
                if !r.is_empty() {
                    if let Some(valid_set) = valid_reasons {
                        if !valid_set.contains(r) {
                            let mut valid_list: Vec<String> = valid_set.iter().cloned().collect();
                            valid_list.sort();
                            violations.push(ReasonViolation {
                                filepath: filepath_str.clone(),
                                line: src_line,
                                message: format!(
                                    "coverage:ignore has unknown reason \"{}\" (valid: {})",
                                    r,
                                    valid_list.join(", ")
                                ),
                            });
                        }
                    }
                }
            }
        }
    }
    violations
}
