//! Automatic SPSS-compliant variable name sanitization for external tabular headers.

use std::collections::HashSet;

use stat_core::metadata::{
    validate_variable_name, MAX_VARIABLE_NAME_BYTES, SPSS_RESERVED_KEYWORDS,
};

/// Result of sanitizing one raw header string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedColumn {
    /// Valid, unique SPSS variable name.
    pub name: String,
    /// Original raw header if the name had to be modified (assigned to `VariableMetadata.label`).
    pub original_label: Option<String>,
}

/// Truncates `s` so that its UTF-8 byte length is at most `max_bytes` without
/// splitting a multi-byte scalar value.
fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn is_valid_body_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '$' | '#' | '@')
}

fn trim_trailing_invalid(s: &str) -> &str {
    s.trim_end_matches(['.', '_'])
}

/// Sanitizes a single raw column header into a valid SPSS base name (before deduplication).
fn sanitize_base(raw: &str) -> String {
    if validate_variable_name(raw).is_ok() {
        return raw.to_string();
    }

    let mut buf = String::with_capacity(raw.len().min(MAX_VARIABLE_NAME_BYTES));
    let mut prev_underscore = false;
    for c in raw.chars() {
        if is_valid_body_char(c) {
            buf.push(c);
            prev_underscore = c == '_';
        } else if !prev_underscore && !buf.is_empty() {
            buf.push('_');
            prev_underscore = true;
        }
    }

    let mut trimmed = trim_trailing_invalid(&buf).to_string();
    if trimmed.is_empty() {
        trimmed = "V".to_string();
    }

    if let Some(first) = trimmed.chars().next() {
        if !(first.is_alphabetic() || first == '@') {
            trimmed.insert(0, 'V');
        }
    }

    if SPSS_RESERVED_KEYWORDS
        .iter()
        .any(|kw| kw.eq_ignore_ascii_case(&trimmed))
    {
        trimmed.push_str("_1");
    }

    let truncated = trim_trailing_invalid(truncate_utf8_bytes(&trimmed, MAX_VARIABLE_NAME_BYTES));
    if truncated.is_empty() {
        "V".to_string()
    } else {
        truncated.to_string()
    }
}

/// Converts arbitrary external column headers into valid, case-insensitively unique
/// SPSS variable names while preserving modified original headers as variable labels.
pub fn sanitize_column_names(raw_headers: &[String]) -> Vec<SanitizedColumn> {
    let mut used: HashSet<String> = HashSet::with_capacity(raw_headers.len());
    let mut result = Vec::with_capacity(raw_headers.len());

    for raw in raw_headers {
        let base = sanitize_base(raw);
        let mut candidate = base.clone();

        if used.contains(&candidate.to_lowercase()) {
            let mut idx: usize = 1;
            loop {
                let suffix = format!("_{idx}");
                let max_prefix = MAX_VARIABLE_NAME_BYTES.saturating_sub(suffix.len());
                let prefix = trim_trailing_invalid(truncate_utf8_bytes(&base, max_prefix));
                let prefix = if prefix.is_empty() { "V" } else { prefix };
                let trial = format!("{prefix}{suffix}");
                if !used.contains(&trial.to_lowercase()) && validate_variable_name(&trial).is_ok() {
                    candidate = trial;
                    break;
                }
                idx += 1;
            }
        }

        // Fallback safety check (cannot fail given sanitize_base guarantees).
        if validate_variable_name(&candidate).is_err() {
            let mut idx = 1usize;
            loop {
                let trial = format!("VAR_{idx}");
                if !used.contains(&trial.to_lowercase()) {
                    candidate = trial;
                    break;
                }
                idx += 1;
            }
        }

        used.insert(candidate.to_lowercase());
        let original_label = if candidate == *raw {
            None
        } else {
            Some(raw.clone())
        };
        result.push(SanitizedColumn {
            name: candidate,
            original_label,
        });
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_headers_and_preserves_labels() {
        let headers = vec![
            "age".to_string(),
            "Nama Lengkap".to_string(),
            "1st Score".to_string(),
            "AND".to_string(),
            "nilai.".to_string(),
            "Score".to_string(),
            "Score".to_string(),
            "".to_string(),
            "a".repeat(70),
        ];

        let sanitized = sanitize_column_names(&headers);
        assert_eq!(sanitized[0].name, "age");
        assert_eq!(sanitized[0].original_label, None);

        assert_eq!(sanitized[1].name, "Nama_Lengkap");
        assert_eq!(sanitized[1].original_label.as_deref(), Some("Nama Lengkap"));

        assert_eq!(sanitized[2].name, "V1st_Score");
        assert_eq!(sanitized[2].original_label.as_deref(), Some("1st Score"));

        assert_eq!(sanitized[3].name, "AND_1");
        assert_eq!(sanitized[3].original_label.as_deref(), Some("AND"));

        assert_eq!(sanitized[4].name, "nilai");
        assert_eq!(sanitized[4].original_label.as_deref(), Some("nilai."));

        assert_eq!(sanitized[5].name, "Score");
        assert_eq!(sanitized[5].original_label, None);

        assert_eq!(sanitized[6].name, "Score_1");
        assert_eq!(sanitized[6].original_label.as_deref(), Some("Score"));

        assert_eq!(sanitized[7].name, "V");
        assert_eq!(sanitized[7].original_label.as_deref(), Some(""));

        assert!(sanitized[8].name.len() <= MAX_VARIABLE_NAME_BYTES);
        for item in &sanitized {
            assert!(
                validate_variable_name(&item.name).is_ok(),
                "{} must be valid",
                item.name
            );
        }
    }
}
