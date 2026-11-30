//! Ignore rules: plain patterns that file routine mail away without AI.
//!
//! A rule matches when its sender pattern matches the sender and its
//! subject pattern matches the subject. An empty pattern matches anything,
//! but a rule needs at least one. Patterns are regular expressions and
//! ignore case. The sender is matched as `Name <address>`, so a pattern can
//! use either part.

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IgnoreRule {
    /// Shown in the app, such as "OCBC transfer notices".
    pub name: String,
    pub enabled: bool,
    /// Matched against `Name <address>`. Empty matches any sender.
    pub from: String,
    /// Matched against the subject. Empty matches any subject.
    pub subject: String,
}

/// Rules for mail the company never needs to act on. The user can edit or
/// turn these off in Settings.
pub fn default_ignore_rules() -> Vec<IgnoreRule> {
    vec![
        IgnoreRule {
            name: "OCBC transfer and payment notices".into(),
            enabled: true,
            from: r"[@.]ocbc\.com(\.sg)?>?$".into(),
            subject: r"teleremittance|telegraphic transfer|(transfer|payment|paynow|remittance)\b.*\bsuccessful|successful(ly)?\b.*\b(transfer|payment|paid|sent)".into(),
        },
        IgnoreRule {
            name: "Interactive Brokers".into(),
            enabled: true,
            from: r"[@.](interactivebrokers\.(com|com\.sg|co\.uk|com\.hk|ie)|ibkr\.com)>?$".into(),
            subject: String::new(),
        },
    ]
}

fn compile(pattern: &str, rule: &str, field: &str) -> Result<Option<Regex>> {
    let p = pattern.trim();
    if p.is_empty() {
        return Ok(None);
    }
    RegexBuilder::new(p)
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .map(Some)
        .map_err(|e| {
            Error::Invalid(format!(
                "the {field} pattern of rule \"{rule}\" is not valid: {}",
                e.to_string().lines().last().unwrap_or("bad pattern")
            ))
        })
}

/// Rules ready to match. Disabled rules are left out.
#[derive(Debug, Default)]
pub struct IgnoreRules(Vec<(String, Option<Regex>, Option<Regex>)>);

impl IgnoreRules {
    /// Checks every rule, enabled or not, so a broken one is reported
    /// when the settings are saved rather than later.
    pub fn new(rules: &[IgnoreRule]) -> Result<Self> {
        let mut out = Vec::new();
        for r in rules {
            let name = if r.name.trim().is_empty() {
                "unnamed"
            } else {
                r.name.trim()
            };
            let from = compile(&r.from, name, "sender")?;
            let subject = compile(&r.subject, name, "subject")?;
            if from.is_none() && subject.is_none() {
                return Err(Error::Invalid(format!(
                    "rule \"{name}\" needs a sender or a subject pattern, or it would hide all mail"
                )));
            }
            if r.enabled {
                out.push((name.to_string(), from, subject));
            }
        }
        Ok(Self(out))
    }

    /// The name of the first rule that matches, if any.
    pub fn matching(&self, from_name: &str, from_addr: &str, subject: &str) -> Option<&str> {
        let sender = format!("{} <{}>", from_name.trim(), from_addr.trim());
        self.0
            .iter()
            .find(|(_, from, subj)| {
                from.as_ref().is_none_or(|re| re.is_match(&sender))
                    && subj.as_ref().is_none_or(|re| re.is_match(subject))
            })
            .map(|(name, _, _)| name.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> IgnoreRules {
        IgnoreRules::new(&default_ignore_rules()).unwrap()
    }

    #[test]
    fn ocbc_transfer_notices_match() {
        let r = defaults();
        for subject in [
            "Teleremittance Advice",
            "OCBC Alert: Telegraphic Transfer",
            "Funds Transfer Successful",
            "PayNow transfer successful",
            "Your payment was successful",
            "You have successfully transferred SGD 100",
        ] {
            assert_eq!(
                r.matching("OCBC Bank", "notifications@ocbc.com", subject),
                Some("OCBC transfer and payment notices"),
                "{subject}"
            );
        }
        assert!(r
            .matching("OCBC", "alerts@info.ocbc.com.sg", "Transfer successful")
            .is_some());
    }

    #[test]
    fn other_ocbc_mail_and_lookalikes_do_not_match() {
        let r = defaults();
        // Not a transfer notice.
        assert!(r
            .matching("OCBC", "notifications@ocbc.com", "Your monthly statement")
            .is_none());
        // Someone else's domain that merely contains the name.
        assert!(r
            .matching("X", "billing@notocbc.com", "Transfer successful")
            .is_none());
        assert!(r
            .matching("X", "ocbc.com@evil.example", "Transfer successful")
            .is_none());
    }

    #[test]
    fn all_interactive_brokers_mail_matches() {
        let r = defaults();
        for addr in [
            "donotreply@interactivebrokers.com",
            "x@mail.interactivebrokers.com.sg",
            "news@ibkr.com",
        ] {
            assert_eq!(
                r.matching("Interactive Brokers", addr, "Daily Activity Statement"),
                Some("Interactive Brokers"),
                "{addr}"
            );
        }
        assert!(r
            .matching("Tan", "tan@customer.sg", "Interactive Brokers account")
            .is_none());
    }

    #[test]
    fn disabled_rules_are_skipped_but_still_checked() {
        let mut rules = default_ignore_rules();
        for r in &mut rules {
            r.enabled = false;
        }
        let r = IgnoreRules::new(&rules).unwrap();
        assert!(r.is_empty());

        rules[0].from = "(".into();
        assert!(IgnoreRules::new(&rules).is_err());
    }

    #[test]
    fn a_rule_needs_a_pattern() {
        let rule = IgnoreRule {
            name: "all".into(),
            enabled: true,
            from: " ".into(),
            subject: String::new(),
        };
        let e = IgnoreRules::new(&[rule]).unwrap_err().to_string();
        assert!(e.contains("would hide all mail"), "{e}");
    }
}
