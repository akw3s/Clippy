//! SSH configuration parsing for Studio's Remote module.
//!
//! This module reads the subset of `~/.ssh/config` Studio needs to connect to
//! hosts: `Host` blocks, `HostName`, `User`, `Port`, `IdentityFile`, and
//! `ProxyJump`. Network transport and SFTP build on top of these resolved
//! settings. No OpenSSH process or network access is used here.

use std::fmt;

/// A parsed SSH client configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshConfig {
    blocks: Vec<HostBlock>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct HostBlock {
    /// `None` means a global block (options set before the first `Host`).
    patterns: Option<Vec<String>>,
    options: Vec<(String, Vec<String>)>,
}

/// Connection settings resolved for a host alias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHost {
    pub alias: String,
    pub hostname: String,
    pub user: Option<String>,
    pub port: u16,
    /// Identity files in OpenSSH evaluation order.
    pub identity_files: Vec<String>,
    pub proxy_jump: Option<String>,
}

/// Errors from resolving parsed SSH settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshConfigError {
    InvalidPort { alias: String, value: String },
}

impl fmt::Display for SshConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPort { alias, value } => {
                write!(f, "invalid SSH port `{value}` for host `{alias}`")
            }
        }
    }
}

impl std::error::Error for SshConfigError {}

impl SshConfig {
    /// Parses OpenSSH client config text.
    ///
    /// Unsupported keywords are ignored, and `Match` blocks are skipped
    /// entirely rather than being applied unconditionally. Comments and both
    /// `Key value` and `Key=value` forms are accepted.
    pub fn parse(text: &str) -> Self {
        let mut config = Self::default();
        let mut current_block: Option<usize> = None;
        let mut in_unsupported_match = false;

        for raw_line in text.lines() {
            let Some((keyword, value)) = split_keyword(raw_line) else {
                continue;
            };
            let args = tokenize(value);
            let keyword = keyword.to_ascii_lowercase();

            if keyword == "host" {
                in_unsupported_match = false;
                if !args.is_empty() {
                    config.blocks.push(HostBlock {
                        patterns: Some(args),
                        options: Vec::new(),
                    });
                    current_block = Some(config.blocks.len() - 1);
                }
                continue;
            }

            if keyword == "match" {
                // Conditional blocks depend on runtime state we do not have at
                // parse time. Ignore their options until the next Host block.
                in_unsupported_match = true;
                current_block = None;
                continue;
            }

            if in_unsupported_match || args.is_empty() {
                continue;
            }

            let block_index = match current_block {
                Some(index) => index,
                None => {
                    config.blocks.push(HostBlock::default());
                    current_block = Some(config.blocks.len() - 1);
                    config.blocks.len() - 1
                }
            };
            config.blocks[block_index].options.push((keyword, args));
        }

        config
    }

    /// Returns concrete host aliases declared by `Host` lines, in file order.
    ///
    /// Pattern wildcards and negations are excluded; the result is intended
    /// for host pickers and bookmark bootstrapping, not config evaluation.
    pub fn host_aliases(&self) -> Vec<&str> {
        let mut aliases = Vec::new();
        for block in &self.blocks {
            let Some(patterns) = &block.patterns else {
                continue;
            };
            for pattern in patterns {
                if pattern.starts_with('!')
                    || pattern.contains('*')
                    || pattern.contains('?')
                    || aliases.contains(&pattern.as_str())
                {
                    continue;
                }
                aliases.push(pattern.as_str());
            }
        }
        aliases
    }

    /// Resolves the effective settings for `alias`.
    ///
    /// As in OpenSSH, the first value obtained for scalar options wins.
    /// `IdentityFile` is cumulative across all matching blocks.
    pub fn resolve(&self, alias: &str) -> Result<ResolvedHost, SshConfigError> {
        let mut hostname: Option<String> = None;
        let mut user: Option<String> = None;
        let mut port: Option<String> = None;
        let mut identity_files = Vec::new();
        let mut proxy_jump: Option<String> = None;

        for block in &self.blocks {
            if !block_applies(block, alias) {
                continue;
            }

            for (keyword, args) in &block.options {
                let Some(value) = args.first() else {
                    continue;
                };

                match keyword.as_str() {
                    "hostname" => {
                        if hostname.is_none() {
                            hostname = Some(value.clone());
                        }
                    }
                    "user" => {
                        if user.is_none() {
                            user = Some(value.clone());
                        }
                    }
                    "port" => {
                        if port.is_none() {
                            port = Some(value.clone());
                        }
                    }
                    "proxyjump" => {
                        if proxy_jump.is_none() {
                            proxy_jump = Some(value.clone());
                        }
                    }
                    "identityfile" => identity_files.push(value.clone()),
                    _ => {}
                }
            }
        }

        let port = match port {
            Some(value) => value
                .parse::<u16>()
                .ok()
                .filter(|port| *port != 0)
                .ok_or_else(|| SshConfigError::InvalidPort {
                    alias: alias.to_owned(),
                    value,
                })?,
            None => 22,
        };

        Ok(ResolvedHost {
            alias: alias.to_owned(),
            hostname: hostname.unwrap_or_else(|| alias.to_owned()),
            user,
            port,
            identity_files,
            proxy_jump,
        })
    }
}

fn block_applies(block: &HostBlock, alias: &str) -> bool {
    let Some(patterns) = &block.patterns else {
        return true;
    };

    let alias = alias.to_ascii_lowercase();
    let mut has_positive_match = false;

    for pattern in patterns {
        if let Some(negated) = pattern.strip_prefix('!') {
            if wildcard_matches(&negated.to_ascii_lowercase(), &alias) {
                return false;
            }
        } else if wildcard_matches(&pattern.to_ascii_lowercase(), &alias) {
            has_positive_match = true;
        }
    }

    has_positive_match
}

/// Matches a host pattern supporting `*` (any sequence) and `?` (one char).
fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<usize> = None;
    let mut star_text = 0;

    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            star_text = t;
        } else if let Some(star_index) = star {
            p = star_index + 1;
            star_text += 1;
            t = star_text;
        } else {
            return false;
        }
    }

    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

fn split_keyword(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }

    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    if end == 0 {
        return None;
    }

    let keyword = &line[..end];
    let value = line[end..].trim_start();
    let value = value.strip_prefix('=').unwrap_or(value).trim_start();
    Some((keyword, value))
}

fn tokenize(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = value.chars();

    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\\' && q == '"' {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            } else {
                current.push(c);
            }
            in_token = true;
            continue;
        }

        match c {
            '#' if !in_token => break,
            c if c.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            '"' | '\'' => {
                quote = Some(c);
                in_token = true;
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    in_token = true;
                }
            }
            c => {
                current.push(c);
                in_token = true;
            }
        }
    }

    if in_token {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_basic_host_settings() {
        let config = SshConfig::parse(
            "Host prod\n\
             \tHostName prod.example.com\n\
             \tUser deploy\n\
             \tPort 2222\n\
             \tIdentityFile ~/.ssh/prod_ed25519\n",
        );

        let host = config.resolve("prod").unwrap();
        assert_eq!(host.alias, "prod");
        assert_eq!(host.hostname, "prod.example.com");
        assert_eq!(host.user.as_deref(), Some("deploy"));
        assert_eq!(host.port, 2222);
        assert_eq!(host.identity_files, ["~/.ssh/prod_ed25519"]);
        assert_eq!(host.proxy_jump, None);
    }

    #[test]
    fn unknown_aliases_use_defaults() {
        let config = SshConfig::parse("");
        let host = config.resolve("example.com").unwrap();

        assert_eq!(host.hostname, "example.com");
        assert_eq!(host.user, None);
        assert_eq!(host.port, 22);
        assert!(host.identity_files.is_empty());
    }

    #[test]
    fn applies_global_options_then_first_matching_value() {
        let config = SshConfig::parse(
            "ServerAliveInterval 30\n\
             Host web.example.com\n\
             \tUser special\n\
             Host *.example.com\n\
             \tUser web\n\
             \tPort 2200\n\
             Host * !web.example.com\n\
             \tUser global-user\n\
             \tPort 2022\n",
        );

        let web = config.resolve("web.example.com").unwrap();
        assert_eq!(web.user.as_deref(), Some("special"));
        assert_eq!(web.port, 2200);

        let api = config.resolve("api.example.com").unwrap();
        assert_eq!(api.user.as_deref(), Some("web"));
        assert_eq!(api.port, 2200);

        let other = config.resolve("other.org").unwrap();
        assert_eq!(other.user.as_deref(), Some("global-user"));
        assert_eq!(other.port, 2022);
    }

    #[test]
    fn supports_equals_quotes_comments_and_case_insensitive_keys() {
        let config = SshConfig::parse(
            "HOST \"My Box\" # comment\n\
             HostName=10.0.0.5\n\
             user = \"alice\" # trailing comment\n\
             IDENTITYFILE /keys/id extra-arg-ignored\n\
             ProxyJump = bastion\n",
        );

        let host = config.resolve("my box").unwrap();
        assert_eq!(host.hostname, "10.0.0.5");
        assert_eq!(host.user.as_deref(), Some("alice"));
        assert_eq!(host.identity_files, ["/keys/id"]);
        assert_eq!(host.proxy_jump.as_deref(), Some("bastion"));
    }

    #[test]
    fn identity_files_accumulate_while_scalar_options_do_not_override() {
        let config = SshConfig::parse(
            "Host app\n\
             HostName app.internal\n\
             IdentityFile ~/.ssh/one\n\
             Port 2201\n\
             Host app\n\
             HostName ignored.internal\n\
             IdentityFile ~/.ssh/two\n\
             Port 9999\n",
        );

        let host = config.resolve("app").unwrap();
        assert_eq!(host.hostname, "app.internal");
        assert_eq!(host.port, 2201);
        assert_eq!(host.identity_files, ["~/.ssh/one", "~/.ssh/two"]);
    }

    #[test]
    fn skips_match_blocks_until_the_next_host() {
        let config = SshConfig::parse(
            "Host inner\n\
             User inner-user\n\
             Match exec \"true\"\n\
             HostName should-not-apply\n\
             User match-user\n\
             Host other\n\
             User other-user\n",
        );

        let inner = config.resolve("inner").unwrap();
        assert_eq!(inner.hostname, "inner");
        assert_eq!(inner.user.as_deref(), Some("inner-user"));

        let other = config.resolve("other").unwrap();
        assert_eq!(other.user.as_deref(), Some("other-user"));
    }

    #[test]
    fn lists_concrete_host_aliases_in_file_order() {
        let config = SshConfig::parse(
            "Host web web.example.com *.internal !blocked\n\
             Host backup\n\
             Host web\n",
        );

        assert_eq!(config.host_aliases(), ["web", "web.example.com", "backup"]);
    }

    #[test]
    fn rejects_invalid_ports() {
        let config = SshConfig::parse("Host broken\nPort 70000\n");
        assert_eq!(
            config.resolve("broken"),
            Err(SshConfigError::InvalidPort {
                alias: "broken".into(),
                value: "70000".into(),
            })
        );
    }

    #[test]
    fn wildcard_matching_handles_question_marks_and_stars() {
        assert!(wildcard_matches("web-?.example.com", "web-1.example.com"));
        assert!(wildcard_matches("*", "anything"));
        assert!(wildcard_matches("a*b*c", "a---b---c"));
        assert!(!wildcard_matches("web-?.example.com", "web-12.example.com"));
        assert!(!wildcard_matches("web.example.com", "web2.example.com"));
    }
}
