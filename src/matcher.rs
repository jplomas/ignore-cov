use globset::{Glob, GlobMatcher};
use regex::Regex;
use std::path::{Path, PathBuf};

pub struct PatternMatcher {
    glob_patterns: Vec<(String, GlobMatcher)>,
    regex_patterns: Vec<Regex>,
    root: PathBuf,
}

impl PatternMatcher {
    pub fn new(
        glob_str: &str,
        regex_str: &str,
        root: PathBuf,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut glob_patterns = Vec::new();
        if !glob_str.is_empty() {
            for pattern in glob_str.split(',') {
                let pattern = pattern.trim();
                if !pattern.is_empty() {
                    let glob = Glob::new(pattern)?;
                    let matcher = glob.compile_matcher();
                    glob_patterns.push((pattern.to_string(), matcher));
                }
            }
        }

        let mut regex_patterns = Vec::new();
        if !regex_str.is_empty() {
            for pattern in regex_str.split(',') {
                let pattern = pattern.trim();
                if !pattern.is_empty() {
                    let re = Regex::new(pattern)?;
                    regex_patterns.push(re);
                }
            }
        }

        Ok(Self {
            glob_patterns,
            regex_patterns,
            root,
        })
    }

    pub fn matches_file<P: AsRef<Path>>(&self, path: P) -> Option<String> {
        let path = path.as_ref();
        let abs_path_str = path.to_string_lossy();
        
        let rel_path = path.strip_prefix(&self.root).unwrap_or(path);
        let rel_path_str = rel_path.to_string_lossy();

        // Check glob patterns
        for (pattern_str, matcher) in &self.glob_patterns {
            if matcher.is_match(rel_path) || matcher.is_match(path) {
                return Some(format!("glob pattern '{}'", pattern_str));
            }
        }

        // Check regex patterns
        for re in &self.regex_patterns {
            if re.is_match(&abs_path_str) || re.is_match(&rel_path_str) {
                return Some(format!("regex pattern '{}'", re.as_str()));
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pattern_matcher_glob() {
        let matcher = PatternMatcher::new(
            "**/test/**,**/*_gen.go,**/*_generated.go",
            "",
            PathBuf::from("/repo"),
        )
        .unwrap();

        assert!(matcher.matches_file("/repo/test/foo.rs").is_some());
        assert!(matcher.matches_file("/repo/src/foo_gen.go").is_some());
        assert!(matcher.matches_file("/repo/src/bar_generated.go").is_some());
        assert!(matcher.matches_file("/repo/src/normal.rs").is_none());
    }

    #[test]
    fn test_pattern_matcher_regex() {
        let matcher = PatternMatcher::new(
            "",
            "/test/,.*_generated\\.go$",
            PathBuf::from("/repo"),
        )
        .unwrap();

        assert!(matcher.matches_file("/repo/test/foo.rs").is_some());
        assert!(matcher.matches_file("/repo/src/bar_generated.go").is_some());
        assert!(matcher.matches_file("/repo/src/normal.rs").is_none());
    }
}

