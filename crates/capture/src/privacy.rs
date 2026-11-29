//! "Never record" rules for "All day": while the front window belongs to a listed app, or its title
//! holds a listed word, the recording pauses by itself and resumes when that window leaves the front.
//!
//! Windows only lets a process hide its own windows from capture (`SetWindowDisplayAffinity`), so
//! another app's window cannot be cut out of the picture: pausing is the honest way. A listed window
//! that is visible but not in front (side by side) can still be seen; the Settings text says so.

use serde::{Deserialize, Serialize};

/// The rules. App names match the program file name without case and with or without `.exe`
/// (`1Password`, `whatsapp.exe`); title words match whole words without case (`bank` matches
/// "AIB Bank - login" but not "Bankrupt stories").
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct NeverRecord {
    pub apps: Vec<String>,
    pub words: Vec<String>,
}

/// The list a new install starts with: password managers, the Windows sign-in prompt, private
/// chats, and words that mark banking and sign-in pages in a browser title.
pub fn default_rules() -> NeverRecord {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
    NeverRecord {
        apps: s(&["1Password", "Bitwarden", "KeePass", "KeePassXC", "Dashlane", "LastPass", "CredentialUIBroker", "WhatsApp", "Signal", "Messenger"]),
        words: s(&["bank", "banking", "revolut", "paypal", "password", "passwords", "sign in", "log in", "login", "whatsapp", "credit union", "payment", "checkout"]),
    }
}

fn app_key(name: &str) -> String {
    let n = name.trim().to_lowercase();
    let n = n.rsplit(['\\', '/']).next().unwrap_or(&n).to_string();
    n.strip_suffix(".exe").map(str::to_string).unwrap_or(n)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// True when `word` appears in `text` with no letter or digit right before or after it.
fn has_word(text: &str, word: &str) -> bool {
    let (t, w) = (text.to_lowercase(), word.trim().to_lowercase());
    if w.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(i) = t[from..].find(&w) {
        let start = from + i;
        let end = start + w.len();
        let before_ok = t[..start].chars().next_back().is_none_or(|c| !is_word_char(c));
        let after_ok = t[end..].chars().next().is_none_or(|c| !is_word_char(c));
        if before_ok && after_ok {
            return true;
        }
        from = start + t[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// The rule the front window hits (`exe` is its program path or file name, `title` its title), as
/// the person typed it, or None. Apps are checked first.
pub fn blocked_by(rules: &NeverRecord, exe: &str, title: &str) -> Option<String> {
    let key = app_key(exe);
    if !key.is_empty()
        && let Some(a) = rules.apps.iter().find(|a| !app_key(a).is_empty() && app_key(a) == key)
    {
        return Some(a.trim().to_string());
    }
    rules.words.iter().find(|w| has_word(title, w)).map(|w| w.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> NeverRecord {
        NeverRecord { apps: vec!["1Password".into(), "whatsapp.exe".into(), " ".into()], words: vec!["bank".into(), "sign in".into(), "AIB".into(), "".into()] }
    }

    #[test]
    fn apps_match_by_file_name_without_case_or_exe() {
        let r = rules();
        assert_eq!(blocked_by(&r, r"C:\Program Files\1Password\app\8\1Password.exe", "Vault"), Some("1Password".into()));
        assert_eq!(blocked_by(&r, "WhatsApp.exe", "Chats"), Some("whatsapp.exe".into()));
        assert_eq!(blocked_by(&r, "WhatsAppHelper.exe", "Chats"), None, "only the whole name");
        assert_eq!(blocked_by(&r, "", "Chats"), None, "an empty rule or exe never matches");
    }

    #[test]
    fn title_words_match_whole_words_only() {
        let r = rules();
        assert_eq!(blocked_by(&r, "msedge.exe", "AIB Bank - Online"), Some("bank".into()));
        assert_eq!(blocked_by(&r, "msedge.exe", "Bankrupt stories - YouTube"), None);
        assert_eq!(blocked_by(&r, "msedge.exe", "Google - Sign in"), Some("sign in".into()));
        assert_eq!(blocked_by(&r, "msedge.exe", "naive aibx"), None);
        assert_eq!(blocked_by(&r, "msedge.exe", "aib: statements"), Some("AIB".into()));
        assert_eq!(blocked_by(&r, "code.exe", "main.rs - MarzRecorder"), None);
    }

    #[test]
    fn non_ascii_titles_do_not_panic() {
        let r = rules();
        assert_eq!(blocked_by(&r, "x.exe", "Ação bancária – banco"), None);
        assert_eq!(blocked_by(&r, "x.exe", "Café bank ☕"), Some("bank".into()));
    }

    #[test]
    fn defaults_cover_password_managers_and_banks() {
        let r = default_rules();
        assert!(blocked_by(&r, "Bitwarden.exe", "").is_some());
        assert!(blocked_by(&r, "CredentialUIBroker.exe", "Windows Security").is_some());
        assert!(blocked_by(&r, "chrome.exe", "Revolut").is_some());
        assert!(blocked_by(&r, "chrome.exe", "Marz Recorder - YouTube").is_none());
    }
}
