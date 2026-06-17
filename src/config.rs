use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

#[allow(dead_code)]
#[derive(Debug, Deserialize, Clone)]
pub struct ReasonEntry {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ReasonConfig {
    pub reasons: Vec<ReasonEntry>,
}

impl ReasonConfig {
    pub fn to_set(&self) -> HashSet<String> {
        self.reasons.iter().map(|r| r.name.clone()).collect()
    }
}

pub fn load_config<P: AsRef<Path>>(path: P) -> Result<ReasonConfig, Box<dyn std::error::Error>> {
    let content = fs::read_to_string(path)?;
    let config: ReasonConfig = serde_yaml::from_str(&content)?;
    Ok(config)
}
