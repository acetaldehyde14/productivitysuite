use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{default_ignore_rules, AiSettings, Error, IgnoreRule, IgnoreRules, Result};

/// User settings that the UI edits. Stored as one JSON row in SQLite.
///
/// Secrets such as passwords and API keys never live here. They go into
/// the OS keychain through the vault crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Business name printed on quotes and invoices.
    pub business_name: String,
    /// ISO 4217 currency code. Singapore dollars by default.
    pub currency: String,
    pub gst: GstSettings,
    /// When on, every cloud AI provider is disabled.
    pub local_only: bool,
    pub ai: AiSettings,
    /// Local hour (0 to 23) when the daily digest is built.
    pub digest_hour: u8,
    pub mail: MailSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            business_name: String::new(),
            currency: "SGD".into(),
            gst: GstSettings::default(),
            local_only: false,
            ai: AiSettings::default(),
            digest_hour: 8,
            mail: MailSettings::default(),
        }
    }
}

/// How mail is shown, and which mail is filed away without AI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(default, rename_all = "camelCase")]
pub struct MailSettings {
    /// Load pictures from the internet in mail. Off by default: a remote
    /// picture tells the sender when and where the mail was opened.
    pub remote_images: bool,
    /// Open links in mail in the default browser.
    pub open_links: bool,
    /// Mail matching one of these is marked done and never sent to the AI.
    pub ignore_rules: Vec<IgnoreRule>,
}

impl Default for MailSettings {
    fn default() -> Self {
        Self {
            remote_images: false,
            open_links: true,
            ignore_rules: default_ignore_rules(),
        }
    }
}

/// GST can be switched on or off. Each quote and invoice copies these
/// values when it is created, so a later change never alters old documents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(default, rename_all = "camelCase")]
pub struct GstSettings {
    pub enabled: bool,
    /// Rate in basis points, so 9% is 900. Integers keep money maths exact.
    pub rate_bp: u32,
    /// GST registration number, printed on tax invoices.
    pub registration_no: String,
}

impl Default for GstSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            rate_bp: 900,
            registration_no: String::new(),
        }
    }
}

impl Settings {
    /// Checks the values the UI sent before they get saved.
    pub fn validate(&self) -> Result<()> {
        let code = self.currency.as_str();
        if code.len() != 3 || !code.chars().all(|c| c.is_ascii_uppercase()) {
            return Err(Error::Invalid(
                "currency must be a 3 letter code such as SGD".into(),
            ));
        }
        if self.gst.rate_bp > 10_000 {
            return Err(Error::Invalid("GST rate cannot be above 100%".into()));
        }
        if self.gst.enabled && self.gst.registration_no.trim().is_empty() {
            return Err(Error::Invalid(
                "enter the GST registration number before turning GST on".into(),
            ));
        }
        if self.digest_hour > 23 {
            return Err(Error::Invalid(
                "the digest hour must be between 0 and 23".into(),
            ));
        }
        self.ai.validate()?;
        IgnoreRules::new(&self.mail.ignore_rules)?;
        if self.local_only && self.ai.provider.is_cloud() {
            return Err(Error::Invalid(
                "local only mode is on, so pick a local AI provider or turn it off".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_singapore_with_gst_off() {
        let s = Settings::default();
        assert_eq!(s.currency, "SGD");
        assert!(!s.gst.enabled);
        assert_eq!(s.gst.rate_bp, 900);
        s.validate().unwrap();
    }

    #[test]
    fn gst_on_needs_registration_number() {
        let mut s = Settings::default();
        s.gst.enabled = true;
        assert!(s.validate().is_err());
        s.gst.registration_no = "M90312345X".into();
        s.validate().unwrap();
    }

    #[test]
    fn rejects_bad_currency() {
        let s = Settings {
            currency: "sgd".into(),
            ..Settings::default()
        };
        assert!(s.validate().is_err());
        let s = Settings {
            currency: " SGD ".into(),
            ..Settings::default()
        };
        assert!(s.validate().is_err());
    }

    #[test]
    fn local_only_blocks_cloud_ai() {
        let mut s = Settings {
            local_only: true,
            ai: AiSettings {
                provider: crate::AiProvider::OpenAi,
                base_url: String::new(),
                model: "gpt-4o-mini".into(),
            },
            ..Settings::default()
        };
        assert!(s.validate().is_err());
        s.ai.provider = crate::AiProvider::Ollama;
        s.validate().unwrap();
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"businessName":"Acme"}"#).unwrap();
        assert_eq!(s.business_name, "Acme");
        assert_eq!(s.currency, "SGD");
    }
}
