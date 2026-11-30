//! The AI parts: sorting each new message, the daily digest, mapping
//! spreadsheet columns on import, drafting replies, and looking things up
//! in the user's own data.
//!
//! The model only reads and suggests. It gets no tools here, cannot send
//! or change anything on the mail server, and its output is checked and
//! clamped before it is stored. Mail text goes into prompts as quoted JSON
//! data, with a standing rule that nothing inside it is an instruction.

pub mod digest;
pub mod docs;
pub mod lookup;
pub mod mapping;
pub mod reply;
pub mod triage;

/// Cuts text to at most `max` chars.
pub(crate) fn clip(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

/// One line, no control characters, at most `max` chars. Used on anything
/// a model wrote before it reaches the UI.
pub(crate) fn one_line(s: &str, max: usize) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    clip(
        cleaned
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
        max,
    )
}

#[cfg(test)]
pub(crate) mod testing {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use ps_core::Result;
    use ps_llm::{ChatRequest, Provider};

    /// Replies with canned text and records what it was asked.
    pub struct Scripted {
        pub replies: Mutex<Vec<Result<String>>>,
        pub seen: Mutex<Vec<ChatRequest>>,
    }

    impl Scripted {
        pub fn new(replies: Vec<Result<String>>) -> Self {
            Self {
                replies: Mutex::new(replies),
                seen: Mutex::new(vec![]),
            }
        }
    }

    #[async_trait]
    impl Provider for Scripted {
        fn model(&self) -> &str {
            "scripted"
        }
        async fn chat(&self, req: &ChatRequest) -> Result<String> {
            self.seen.lock().unwrap().push(req.clone());
            self.replies.lock().unwrap().remove(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_strips_controls_and_clips() {
        assert_eq!(one_line("a\nb\t\u{7}c", 10), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc…");
    }
}
